//! SPS walkers behind [`transfer_characteristics`]: the full AVC and HEVC
//! sequence-parameter-set field walks, keeping the VUI transfer_characteristics
//! and the picture size (and, for HEVC, the sizes of the short-term RPS sets,
//! which the walk needs to stay in sync). The AVC walk also keeps what a slice
//! header needs: MPEG-TS has no table that says where a picture starts.

use super::{
    bad, emulation_prevention_decode, hvcc_order, parse_avcc, parse_hvcc, rbsp_trailing_bits,
    BitReader,
};
use crate::error::Result;
use crate::media::{CodecId, FormatId, MediaInfo};

/// The parsed values that have a use here. The full sequence-parameter-set
/// parse is ported (field order and skips match
/// avc_parser_seq_parameter_set_rbsp, vod/avc_parser.c:172-314).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct AvcSps {
    pub(crate) transfer_characteristics: u8,
    /// The cropped picture size.
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) separate_colour_plane: bool,
    pub(crate) frame_num_bits: u32,
    pub(crate) frame_mbs_only: bool,
}

fn avc_skip_scaling_list(r: &mut BitReader<'_>, size: i32) {
    let mut last: i64 = 8;
    let mut next: i64 = 8;
    for _ in 0..size {
        if next != 0 {
            let delta = r.get_se();
            next = (last + delta as i64) & 0xff;
        }
        if next == 0 {
            // last stays
        } else {
            last = next;
        }
    }
}

/// The luma samples of one chroma sample, across and down.
fn chroma_subsampling(chroma_format_idc: u32) -> (u64, u64) {
    match chroma_format_idc {
        1 => (2, 2),
        2 => (2, 1),
        _ => (1, 1),
    }
}

/// `size` less its cropped border; 0 for a size that no picture has.
fn cropped(size: u64, crop: u64) -> u32 {
    u32::try_from(size.saturating_sub(crop)).unwrap_or(0)
}

/// Ports avc_parser_parse_vui_parameters (vod/avc_parser.c:70-150).
fn avc_parse_vui(sps: &mut AvcSps, r: &mut BitReader<'_>) {
    if r.get_one() != 0 {
        // aspect_ratio_info_present_flag
        if r.get(8) == 255 {
            // EXTENDED_SAR, avc_hevc_parser.h:9
            r.skip(16); // sar_width
            r.skip(16); // sar_height
        }
    }
    if r.get_one() != 0 {
        // overscan_info_present_flag
        r.get_one(); // overscan_appropriate_flag
    }
    if r.get_one() != 0 {
        // video_signal_type_present_flag
        r.skip(3); // video_format
        r.get_one(); // video_full_range_flag
        if r.get_one() != 0 {
            // colour_description_present_flag
            r.skip(8); // colour_primaries
            sps.transfer_characteristics = r.get(8) as u8;
            r.skip(8); // matrix_coefficients
        }
    }
    if r.get_one() != 0 {
        // chroma_loc_info_present_flag
        r.skip_ue(); // chroma_sample_loc_type_top_field
        r.skip_ue(); // chroma_sample_loc_type_bottom_field
    }
    if r.get_one() != 0 {
        // timing_info_present_flag
        r.skip(32); // num_units_in_tick
        r.skip(32); // time_scale
        r.get_one(); // fixed_frame_rate_flag
    }
    let nal_hrd = r.get_one();
    let vcl_hrd = r.get_one();
    if nal_hrd != 0 || vcl_hrd != 0 {
        r.get_one(); // low_delay_hrd_flag
    }
    r.get_one(); // pic_struct_present_flag
    if r.get_one() != 0 {
        // bitstream_restriction_flag
        r.get_one(); // motion_vectors_over_pic_boundaries_flag
        r.skip_ue(); // max_bytes_per_pic_denom
        r.skip_ue(); // max_bits_per_mb_denom
        r.skip_ue(); // log2_max_mv_length_horizontal
        r.skip_ue(); // log2_max_mv_length_vertical
        r.skip_ue(); // num_reorder_frames
        r.skip_ue(); // max_dec_frame_buffering
    }
}

/// Ports avc_parser_skip_hrd_parameters (vod/avc_parser.c:49-67).
fn avc_skip_hrd(r: &mut BitReader<'_>) {
    let cpb_cnt = r.get_ue(); // cpb_cnt_minus1
    r.skip(4); // bit_rate_scale
    r.skip(4); // cpb_size_scale
    let mut i: u32 = 0;
    while i <= cpb_cnt && !r.eof {
        r.skip_ue(); // bit_rate_value_minus1
        r.skip_ue(); // cpb_size_value_minus1
        r.get_one(); // cbr_flag
        i += 1;
    }
    r.skip(5); // initial_cpb_removal_delay_length_minus1
    r.skip(5); // cpb_removal_delay_length_minus1
    r.skip(5); // dpb_output_delay_length_minus1
    r.skip(5); // time_offset_length
}

/// Ports avc_parser_seq_parameter_set_rbsp (vod/avc_parser.c:172-314): full
/// field walk, keeping only the transfer characteristics. NAL header byte
/// already stripped; `data` is the RBSP (emulation prevention already decoded
/// by the caller).
pub(crate) fn avc_parse_sps(data: &[u8]) -> Result<AvcSps> {
    let mut r = BitReader::new(data);
    let mut sps = AvcSps::default();
    let profile_idc = r.get(8);
    r.get_one(); // constraint_set0_flag
    r.get_one(); // constraint_set1_flag
    r.get_one(); // constraint_set2_flag
    r.skip(5); // reserved_zero_5bits
    r.skip(8); // level_idc
    if r.get_ue() >= 32 {
        // seq_parameter_set_id, MAX_SPS_COUNT
        return Err(bad("invalid AVC sps id"));
    }
    let mut chroma_format_idc = 1;
    match profile_idc {
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135 => {
            chroma_format_idc = r.get_ue();
            if chroma_format_idc == 3 {
                sps.separate_colour_plane = r.get_one() != 0;
            }
            r.skip_ue(); // bit_depth_luma_minus8
            r.skip_ue(); // bit_depth_chroma_minus8
            r.get_one(); // qpprime_y_zero_transform_bypass_flag
            if r.get_one() != 0 {
                // seq_scaling_matrix_present_flag
                let mut limit: u32 = 8;
                if chroma_format_idc == 3 {
                    limit = 12;
                }
                for i in 0..limit {
                    if r.get_one() != 0 {
                        // seq_scaling_list_present_flag
                        if i < 6 {
                            avc_skip_scaling_list(&mut r, 16);
                        } else {
                            avc_skip_scaling_list(&mut r, 64);
                        }
                    }
                }
            }
        }
        _ => {}
    }
    sps.frame_num_bits = r.get_ue().min(12) + 4; // log2_max_frame_num_minus4
    let pic_order_cnt_type = r.get_ue();
    match pic_order_cnt_type {
        0 => {
            r.skip_ue(); // log2_max_pic_order_cnt_lsb_minus4
        }
        1 => {
            r.get_one(); // delta_pic_order_always_zero_flag
            r.skip_se(); // offset_for_non_ref_pic
            r.skip_se(); // offset_for_top_to_bottom_field
            let n = r.get_ue(); // num_ref_frames_in_pic_order_cnt_cycle
            let mut i: u32 = 0;
            while i < n && !r.eof {
                r.skip_se(); // offset_for_ref_frame[i]
                i += 1;
            }
        }
        _ => {}
    }
    r.skip_ue(); // num_ref_frames
    r.get_one(); // gaps_in_frame_num_value_allowed_flag
    let width_mbs = u64::from(r.get_ue()) + 1; // pic_width_in_mbs_minus1
    let height_units = u64::from(r.get_ue()) + 1; // pic_height_in_map_units_minus1
    sps.frame_mbs_only = r.get_one() != 0; // frame_mbs_only_flag
    if !sps.frame_mbs_only {
        r.get_one(); // mb_adaptive_frame_field_flag
    }
    let fields = if sps.frame_mbs_only { 1 } else { 2 };
    let (mut crop_x, mut crop_y) = (0, 0);
    r.get_one(); // direct_8x8_inference_flag
    if r.get_one() != 0 {
        // frame_cropping_flag: left and right, then top and bottom
        crop_x = u64::from(r.get_ue()) + u64::from(r.get_ue());
        crop_y = u64::from(r.get_ue()) + u64::from(r.get_ue());
    }
    let (sub_x, sub_y) = chroma_subsampling(chroma_format_idc);
    sps.width = cropped(width_mbs * 16, crop_x * sub_x);
    sps.height = cropped(height_units * 16 * fields, crop_y * sub_y * fields);
    if r.get_one() != 0 {
        // vui_parameters_present_flag
        avc_parse_vui(&mut sps, &mut r);
    }
    if r.eof {
        return Err(bad("truncated AVC SPS"));
    }
    if !rbsp_trailing_bits(&mut r) {
        return Err(bad("invalid AVC SPS trailing bits"));
    }
    Ok(sps)
}

#[derive(Default)]
pub(crate) struct HevcSps {
    pub(crate) transfer_characteristics: u8,
    pub(crate) chroma_format_idc: u32,
    pub(crate) bit_depth_luma: u32,
    pub(crate) bit_depth_chroma: u32,
    pub(crate) max_sub_layers_minus1: u32,
    pub(crate) log2_max_pic_order_cnt_lsb: u32,
    pub(crate) num_delta_pocs: Vec<u32>,
    /// The picture size inside the conformance window.
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// Ports hevc_parser_skip_profile_tier_level (vod/hevc_parser.c:350-409).
fn hevc_skip_profile_tier_level(
    r: &mut BitReader<'_>,
    profile_present: bool,
    max_sub_layers_minus1: u32,
) {
    if profile_present {
        r.skip(2); // general_profile_space
        r.get_one(); // general_tier_flag
        r.skip(5); // general_profile_idc
        r.skip(32); // general_profile_compatibility_flag
        r.get_one(); // general_progressive_source_flag
        r.get_one(); // general_interlaced_source_flag
        r.get_one(); // general_non_packed_constraint_flag
        r.get_one(); // general_frame_only_constraint_flag
        r.skip(43); // general_reserved_zero_43bits
        r.get_one(); // general_reserved_zero_bit
    }
    r.skip(8); // general_level_idc
    let mut sub_profile: u32 = 0;
    let mut sub_level: u32 = 0;
    let mut i: u32 = 0;
    while i < max_sub_layers_minus1 && !r.eof {
        sub_profile |= r.get_one() << i;
        sub_level |= r.get_one() << i;
        i += 1;
    }
    if max_sub_layers_minus1 > 0 {
        for _ in max_sub_layers_minus1..8 {
            r.skip(2); // reserved_zero_2bits[i]
        }
    }
    let mut i: u32 = 0;
    while i < max_sub_layers_minus1 && !r.eof {
        if (sub_profile >> i) & 1 != 0 {
            r.skip(2);
            r.get_one();
            r.skip(5);
            r.skip(32);
            r.get_one();
            r.get_one();
            r.get_one();
            r.get_one();
            r.skip(43);
            r.get_one();
        }
        if (sub_level >> i) & 1 != 0 {
            r.skip(8); // sub_layer_level_idc[i]
        }
        i += 1;
    }
}

/// Ports hevc_parser_skip_scaling_list_data (vod/hevc_parser.c:412-445).
fn hevc_skip_scaling_list_data(r: &mut BitReader<'_>) {
    for size_id in 0u32..4 {
        let inc: u32 = if size_id == 3 { 3 } else { 1 };
        let mut matrix_id: u32 = 0;
        while matrix_id < 6 {
            if r.get_one() == 0 {
                // scaling_list_pred_mode_flag
                r.skip_ue(); // scaling_list_pred_matrix_id_delta
            } else {
                let mut coef_num: u32 = 64;
                let c: i64 = 1 << (4 + (size_id << 1));
                if c < 64 {
                    coef_num = c as u32;
                }
                if size_id > 1 {
                    r.skip_se(); // scaling_list_dc_coef_minus8
                }
                let mut i: u32 = 0;
                while i < coef_num && !r.eof {
                    r.skip_se(); // scaling_list_delta_coef
                    i += 1;
                }
            }
            matrix_id += inc;
        }
    }
}

/// The most pictures in a short-term reference picture set
/// (hevc_short_term_rps_t, vod/hevc_parser.c).
const HEVC_MAX_DELTA_POCS: u32 = 32;

/// Walks the short-term reference picture set `sps.num_delta_pocs.len()` and
/// keeps the number of its pictures, which the next set needs
/// (hevc_parser_skip_st_ref_pic_set, vod/hevc_parser.c:449-607).
fn hevc_skip_st_rps(r: &mut BitReader<'_>, sps: &mut HevcSps) -> Result<()> {
    let previous = sps.num_delta_pocs.last().copied();
    let mut count = 0;
    if let Some(reference) = previous.filter(|_| r.get_one() != 0) {
        r.get_one(); // delta_rps_sign
        let abs_delta = r.get_ue(); // abs_delta_rps_minus1
        if abs_delta >= 32768 {
            return Err(bad(format!("invalid HEVC abs_delta_rps {abs_delta}")));
        }
        for _ in 0..=reference {
            // used_by_curr_pic_flag, use_delta_flag
            if r.get_one() != 0 || r.get_one() != 0 {
                count += 1;
            }
        }
        if count > HEVC_MAX_DELTA_POCS {
            return Err(bad("too many HEVC refs"));
        }
    } else {
        let num_neg = r.get_ue();
        let num_pos = r.get_ue();
        if num_neg >= 16 || num_pos >= 16 {
            // HEVC_MAX_REFS
            return Err(bad("too many HEVC refs"));
        }
        count = num_neg + num_pos;
        for _ in 0..count {
            r.skip_ue(); // delta_poc_s0_minus1[i], delta_poc_s1_minus1[i]
            r.get_one(); // used_by_curr_pic_s0_flag[i], used_by_curr_pic_s1_flag[i]
        }
    }
    sps.num_delta_pocs.push(count);
    Ok(())
}

/// Ports hevc_parser_skip_vui_parameters (vod/hevc_parser.c:169-258), keeping
/// the transfer characteristics.
fn hevc_parse_vui(r: &mut BitReader<'_>, sps: &mut HevcSps) {
    if r.get_one() != 0 {
        // aspect_ratio_info_present_flag
        if r.get(8) == 255 {
            // EXTENDED_SAR
            r.skip(16); // sar_width
            r.skip(16); // sar_height
        }
    }
    if r.get_one() != 0 {
        // overscan_info_present_flag
        r.get_one(); // overscan_appropriate_flag
    }
    if r.get_one() != 0 {
        // video_signal_type_present_flag
        r.skip(3); // video_format
        r.get_one(); // video_full_range_flag
        if r.get_one() != 0 {
            // colour_description_present_flag
            r.skip(8); // colour_primaries
            sps.transfer_characteristics = r.get(8) as u8;
            r.skip(8); // matrix_coeffs
        }
    }
    if r.get_one() != 0 {
        // chroma_loc_info_present_flag
        r.skip_ue();
        r.skip_ue();
    }
    r.get_one(); // neutral_chroma_indication_flag
    r.get_one(); // field_seq_flag
    r.get_one(); // frame_field_info_present_flag
    if r.get_one() != 0 {
        // default_display_window_flag
        r.skip_ue();
        r.skip_ue();
        r.skip_ue();
        r.skip_ue();
    }
    if r.get_one() != 0 {
        // vui_timing_info_present_flag
        r.skip(32); // vui_num_units_in_tick
        r.skip(32); // vui_time_scale
        if r.get_one() != 0 {
            // vui_poc_proportional_to_timing_flag
            r.skip_ue(); // vui_num_ticks_poc_diff_one_minus1
        }
        if r.get_one() != 0 {
            // vui_hrd_parameters_present_flag
            hevc_skip_hrd(r, true, sps.max_sub_layers_minus1);
        }
    }
    if r.get_one() != 0 {
        // bitstream_restriction_flag
        r.get_one(); // tiles_fixed_structure_flag
        r.get_one(); // motion_vectors_over_pic_boundaries_flag
        r.get_one(); // restricted_ref_pic_lists_flag
        r.skip_ue(); // min_spatial_segmentation_idc
        r.skip_ue(); // max_bytes_per_pic_denom
        r.skip_ue(); // max_bits_per_min_cu_denom
        r.skip_ue(); // log2_max_mv_length_horizontal
        r.skip_ue(); // log2_max_mv_length_vertical
    }
}

/// Ports hevc_parser_hrd_parameters (vod/hevc_parser.c:93-166).
fn hevc_skip_hrd(r: &mut BitReader<'_>, common_inf: bool, max_sub_layers_minus1: u32) {
    let mut nal_hrd: u32 = 0;
    let mut vcl_hrd: u32 = 0;
    let mut sub_pic_hrd: u32 = 0;
    let mut cpb_cnt_minus1: u32 = 0;
    if common_inf {
        nal_hrd = r.get_one();
        vcl_hrd = r.get_one();
        if nal_hrd != 0 || vcl_hrd != 0 {
            sub_pic_hrd = r.get_one();
            if sub_pic_hrd != 0 {
                r.skip(8); // tick_divisor_minus2
                r.skip(5); // du_cpb_removal_delay_increment_length_minus1
                r.get_one(); // sub_pic_cpb_params_in_pic_timing_sei_flag
                r.skip(5); // dpb_output_delay_du_length_minus1
            }
            r.skip(4); // bit_rate_scale
            r.skip(4); // cpb_size_scale
            if sub_pic_hrd != 0 {
                r.skip(4); // cpb_size_du_scale
            }
            r.skip(5); // initial_cpb_removal_delay_length_minus1
            r.skip(5); // au_cpb_removal_delay_length_minus1
            r.skip(5); // dpb_output_delay_length_minus1
        }
    }
    let mut i: u32 = 0;
    while i <= max_sub_layers_minus1 && !r.eof {
        let fixed_general = r.get_one();
        let mut fixed_within: u32 = 1;
        if fixed_general == 0 {
            fixed_within = r.get_one();
        }
        let mut low_delay: u32 = 0;
        if fixed_within != 0 {
            r.skip_ue(); // elemental_duration_in_tc_minus1[i]
        } else {
            low_delay = r.get_one();
        }
        if low_delay == 0 {
            cpb_cnt_minus1 = r.get_ue();
        }
        if nal_hrd != 0 {
            hevc_skip_sub_layer_hrd(r, cpb_cnt_minus1, sub_pic_hrd);
        }
        if vcl_hrd != 0 {
            hevc_skip_sub_layer_hrd(r, cpb_cnt_minus1, sub_pic_hrd);
        }
        i += 1;
    }
}

/// Ports hevc_parser_sub_layer_hrd_parameters (vod/hevc_parser.c:72-90).
fn hevc_skip_sub_layer_hrd(r: &mut BitReader<'_>, cpb_cnt_minus1: u32, sub_pic_hrd: u32) {
    let mut i: u32 = 0;
    while i <= cpb_cnt_minus1 && !r.eof {
        r.skip_ue(); // bit_rate_value_minus1[i]
        r.skip_ue(); // cpb_size_value_minus1[i]
        if sub_pic_hrd != 0 {
            r.skip_ue(); // cpb_size_du_value_minus1[i]
            r.skip_ue(); // bit_rate_du_value_minus1[i]
        }
        r.get_one(); // cbr_flag[i]
        i += 1;
    }
}

/// Ports hevc_parser_skip_sps_range_extension; callers need only the bit
/// consumption; the body is inlined from the range extension skip
/// (vod/hevc_parser.c:261-273).
fn hevc_skip_sps_range_extension(r: &mut BitReader<'_>) {
    r.get_one(); // transform_skip_rotation_enabled_flag
    r.get_one(); // transform_skip_context_enabled_flag
    r.get_one(); // implicit_rdpcm_enabled_flag
    r.get_one(); // explicit_rdpcm_enabled_flag
    r.get_one(); // extended_precision_processing_flag
    r.get_one(); // intra_smoothing_disabled_flag
    r.get_one(); // high_precision_offsets_enabled_flag
    r.get_one(); // persistent_rice_adaptation_enabled_flag
    r.get_one(); // cabac_bypass_alignment_enabled_flag
}

/// Ports hevc_parser_skip_sps_multilayer_extension
/// (vod/hevc_parser.c:312-316, Annex F).
fn hevc_skip_sps_multilayer_extension(r: &mut BitReader<'_>) {
    r.get_one(); // inter_view_mv_vert_constraint_flag
}

/// Ports hevc_parser_skip_sps_3d_extension (vod/hevc_parser.c:319-347, Annex I).
fn hevc_skip_sps_3d_extension(r: &mut BitReader<'_>) {
    for d in 0..=1 {
        r.get_one(); // iv_di_mc_enabled_flag[d]
        r.get_one(); // iv_mv_scal_enabled_flag[d]
        if d == 0 {
            r.skip_ue(); // log2_ivmc_sub_pb_size_minus3[d]
            r.get_one(); // iv_res_pred_enabled_flag[d]
            r.get_one(); // depth_ref_enabled_flag[d]
            r.get_one(); // vsp_mc_enabled_flag[d]
            r.get_one(); // dbbp_enabled_flag[d]
        } else {
            r.get_one(); // tex_mc_enabled_flag[d]
            r.skip_ue(); // log2_texmc_sub_pb_size_minus3[d]
            r.get_one(); // intra_contour_enabled_flag[d]
            r.get_one(); // intra_dc_only_wedge_enabled_flag[d]
            r.get_one(); // cqt_cu_part_pred_enabled_flag[d]
            r.get_one(); // inter_dc_only_enabled_flag[d]
            r.get_one(); // skip_intra_enabled_flag[d]
        }
    }
}

/// Ports avc_hevc_parser_ceil_log2 (vod/avc_hevc_parser.c:158).
pub(crate) fn ceil_log2(mut val: u32) -> u32 {
    let mut result: u32 = 0;
    val = val.wrapping_sub(1);
    while val != 0 {
        val >>= 1;
        result += 1;
    }
    result
}

/// Ports hevc_parser_parse_sps_scc_extension (vod/hevc_parser.c:276-309).
fn hevc_skip_sps_scc_extension(r: &mut BitReader<'_>, sps: &HevcSps) {
    r.get_one(); // sps_curr_pic_ref_enabled_flag
    if r.get_one() != 0 {
        // palette_mode_enabled_flag
        r.skip_ue(); // palette_max_size
        r.skip_ue(); // delta_palette_max_predictor_size
        if r.get_one() != 0 {
            // sps_palette_predictor_initializer_present_flag
            let num_init = r.get_ue() as i64;
            let mut num_comps = 3;
            if sps.chroma_format_idc == 0 {
                num_comps = 1;
            }
            for comp in 0..num_comps {
                let mut depth = sps.bit_depth_luma;
                if comp != 0 {
                    depth = sps.bit_depth_chroma;
                }
                let mut i: i64 = 0;
                while i <= num_init && !r.eof {
                    r.skip(depth as i64);
                    i += 1;
                }
            }
        }
    }
    let _ = r.get(2); // motion_vector_resolution_control_idc
    r.get_one(); // intra_boundary_filtering_disabled_flag
}

/// Ports hevc_parser_seq_parameter_set_rbsp (vod/hevc_parser.c:610-802): full
/// field walk, keeping the transfer characteristics and the short-term RPS
/// sets. The 2-byte NAL header is already stripped; `data` is the RBSP.
pub(crate) fn hevc_parse_sps(data: &[u8]) -> Result<HevcSps> {
    let mut r = BitReader::new(data);
    let mut sps = HevcSps::default();
    r.skip(4); // sps_video_parameter_set_id
    sps.max_sub_layers_minus1 = r.get(3);
    r.get_one(); // sps_temporal_id_nesting_flag
    hevc_skip_profile_tier_level(&mut r, true, sps.max_sub_layers_minus1);
    let id = r.get_ue(); // sps_seq_parameter_set_id, MAX_SPS_COUNT
    if id >= 32 {
        return Err(bad(format!("invalid HEVC sps id {id}")));
    }
    sps.chroma_format_idc = r.get_ue();
    if sps.chroma_format_idc == 3 {
        r.get_one(); // separate_colour_plane_flag
    }
    let width = u64::from(r.get_ue()); // pic_width_in_luma_samples
    let height = u64::from(r.get_ue()); // pic_height_in_luma_samples
    let (mut crop_x, mut crop_y) = (0, 0);
    if r.get_one() != 0 {
        // conformance_window_flag: left and right, then top and bottom
        crop_x = u64::from(r.get_ue()) + u64::from(r.get_ue());
        crop_y = u64::from(r.get_ue()) + u64::from(r.get_ue());
    }
    let (sub_x, sub_y) = chroma_subsampling(sps.chroma_format_idc);
    sps.width = cropped(width, crop_x * sub_x);
    sps.height = cropped(height, crop_y * sub_y);
    let (luma, chroma, order_cnt) = (r.get_ue(), r.get_ue(), r.get_ue());
    if luma > 8 || chroma > 8 || order_cnt > 12 {
        return Err(bad("invalid HEVC bit depth or picture order count size"));
    }
    sps.bit_depth_luma = luma + 8;
    sps.bit_depth_chroma = chroma + 8;
    sps.log2_max_pic_order_cnt_lsb = order_cnt + 4;
    let sub_layer_ordering_info = r.get_one();
    let mut start: u32 = 0;
    if !sub_layer_ordering_info_flag(sub_layer_ordering_info) {
        start = sps.max_sub_layers_minus1;
    }
    let mut i = start;
    while i <= sps.max_sub_layers_minus1 && !r.eof {
        r.skip_ue(); // sps_max_dec_pic_buffering_minus1[i]
        r.skip_ue(); // sps_max_num_reorder_pics[i]
        r.skip_ue(); // sps_max_latency_increase_plus1[i]
        i += 1;
    }
    r.skip_ue(); // log2_min_luma_coding_block_size_minus3
    r.skip_ue(); // log2_diff_max_min_luma_coding_block_size
    r.skip_ue(); // log2_min_luma_transform_block_size_minus2
    r.skip_ue(); // log2_diff_max_min_luma_transform_block_size
    r.skip_ue(); // max_transform_hierarchy_depth_inter
    r.skip_ue(); // max_transform_hierarchy_depth_intra
    if r.get_one() != 0 {
        // scaling_list_enabled_flag
        if r.get_one() != 0 {
            // sps_scaling_list_data_present_flag
            hevc_skip_scaling_list_data(&mut r);
        }
    }
    r.get_one(); // amp_enabled_flag
    r.get_one(); // sample_adaptive_offset_enabled_flag
    if r.get_one() != 0 {
        // pcm_enabled_flag
        r.skip(4); // pcm_sample_bit_depth_luma_minus1
        r.skip(4); // pcm_sample_bit_depth_chroma_minus1
        r.skip_ue(); // log2_min_pcm_luma_coding_block_size_minus3
        r.skip_ue(); // log2_diff_max_min_pcm_luma_coding_block_size
        r.get_one(); // pcm_loop_filter_disabled_flag
    }
    let num_short_term_rps = r.get_ue();
    if num_short_term_rps > 64 {
        // HEVC_MAX_SHORT_TERM_RPS_COUNT
        return Err(bad(format!(
            "invalid num_short_term_ref_pic_sets {num_short_term_rps}"
        )));
    }
    for _ in 0..num_short_term_rps {
        hevc_skip_st_rps(&mut r, &mut sps)?;
    }
    if r.get_one() != 0 {
        // long_term_ref_pics_present_flag
        let num_ltrps = r.get_ue();
        if num_ltrps > 32 {
            // HEVC_MAX_LONG_TERM_RPS_COUNT
            return Err(bad(format!(
                "invalid num_long_term_ref_pics_sps {num_ltrps}"
            )));
        }
        let mut i: u32 = 0;
        while i < num_ltrps && !r.eof {
            r.skip(sps.log2_max_pic_order_cnt_lsb as i64); // lt_ref_pic_poc_lsb_sps[i]
            r.get_one(); // used_by_curr_pic_lt_sps_flag[i]
            i += 1;
        }
    }
    r.get_one(); // sps_temporal_mvp_enabled_flag
    r.get_one(); // strong_intra_smoothing_enabled_flag
    if r.get_one() != 0 {
        // vui_parameters_present_flag
        hevc_parse_vui(&mut r, &mut sps);
    }
    if r.get_one() != 0 {
        // sps_extension_present_flag
        let range_ext = r.get_one();
        let multilayer_ext = r.get_one();
        let d3_ext = r.get_one();
        let scc_ext = r.get_one();
        let ext4bits = r.get(4);
        if range_ext != 0 {
            hevc_skip_sps_range_extension(&mut r);
        }
        if multilayer_ext != 0 {
            hevc_skip_sps_multilayer_extension(&mut r);
        }
        if d3_ext != 0 {
            hevc_skip_sps_3d_extension(&mut r);
        }
        if scc_ext != 0 {
            hevc_skip_sps_scc_extension(&mut r, &sps);
        }
        if ext4bits != 0 {
            if r.eof {
                return Err(bad("truncated HEVC SPS extension"));
            }
            return Ok(sps);
        }
    }
    if r.eof {
        return Err(bad("truncated HEVC SPS"));
    }
    if !rbsp_trailing_bits(&mut r) {
        return Err(bad("invalid HEVC SPS trailing bits"));
    }
    Ok(sps)
}

fn sub_layer_ordering_info_flag(v: u32) -> bool {
    v != 0
}

/// The transfer characteristics of a video track, for the probe's `hdr`, the
/// transcode HDR check and the master's VIDEO-RANGE. MP4 and TS read the
/// parameter sets. MKV takes the Matroska Colour element when it names a transfer, and
/// else the parameter sets: many HDR10 remuxes carry PQ only in the HEVC VUI,
/// and without it Safari is given an HDR stream labelled SDR.
pub fn track_transfer(format: FormatId, info: &MediaInfo) -> u8 {
    let Some(v) = &info.video else {
        return 0;
    };
    let parameter_sets = || match info.codec_id {
        CodecId::AVC | CodecId::HEVC => {
            transfer_characteristics(info.codec_id, &info.extra_data).unwrap_or(0)
        }
        _ => 0,
    };
    let named = match format {
        FormatId::MP4 | FormatId::TS => parameter_sets(),
        // 2 is "unspecified".
        FormatId::MKV if !matches!(v.colour_transfer, 0 | 2) => v.colour_transfer,
        FormatId::MKV => match parameter_sets() {
            0 => v.transfer_chr,
            chr => chr,
        },
        _ => 0,
    };
    // Dolby Vision's own promise about the base layer stands in for a stream
    // that names no transfer.
    match v.dovi.map_or(0, |d| d.base_transfer()) {
        promised @ 1.. if matches!(named, 0 | 2) => promised,
        _ => named,
    }
}

/// Extracts the SPS/VPS transfer characteristics byte
/// (avc_parser_get_transfer_characteristics, vod/avc_parser.c:1024, and the
/// HEVC equivalent, vod/hevc_parser.c:1938): the first non-zero VUI
/// transfer_characteristics across the SPS NALs in the decoder config,
/// defaulting to 0 when no VUI colour description is present.
///
/// `extra_data` is the raw avcC/hvcC box payload. Only AVC and HEVC need it —
/// this mirrors media_format_finalize_track, which only parses transfer
/// characteristics for those two codecs and only when
/// PARSE_FLAG_CODEC_TRANSFER_CHAR is set (vod/media_format.c:23-33).
///
/// Deviation: PPS NALs are not validated. The C parses them too
/// (avc_parser_parse_extra_data walks both arrays), but a PPS carries no VUI
/// and cannot change the result; skipping its validation keeps this a pure
/// SPS-attribute reader.
pub fn transfer_characteristics(codec: CodecId, extra_data: &[u8]) -> Result<u8> {
    match codec {
        CodecId::AVC => {
            let cfg = parse_avcc(extra_data)?;
            for unit in &cfg.sps {
                if unit.is_empty() {
                    continue;
                }
                if unit[0] & 0x1f != 7 {
                    // AVC_NAL_SPS, vod/avc_defs.h:12
                    continue;
                }
                let sps = avc_parse_sps(&emulation_prevention_decode(&unit[1..]))?;
                if sps.transfer_characteristics != 0 {
                    return Ok(sps.transfer_characteristics);
                }
            }
            Ok(0)
        }
        CodecId::HEVC => {
            let cfg = parse_hvcc(extra_data)?;
            for nal_type in hvcc_order(&cfg) {
                if nal_type != 33 {
                    // HEVC_NAL_SPS_NUT, vod/avc_defs.h:42
                    continue;
                }
                if let Some(units) = cfg.arrays.get(&nal_type) {
                    for unit in units {
                        if unit.len() < 2 {
                            // HEVC_NAL_HEADER_SIZE
                            continue;
                        }
                        let sps = hevc_parse_sps(&emulation_prevention_decode(&unit[2..]))?;
                        if sps.transfer_characteristics != 0 {
                            return Ok(sps.transfer_characteristics);
                        }
                    }
                }
            }
            Ok(0)
        }
        _ => Ok(0),
    }
}

import type { ComponentType, ReactNode } from 'react'
import { LOOK, SCHEME, SUBTITLE_STYLE } from '@kow/shared'
import { BADGE_CHOICES } from '../badges/model'
import { CARD_SIZE } from '../cardSize'
import { PLAYER_GLASS } from '../player/glass/settings'
import { HOME_LAYOUT } from '../storageKeys'
import { BadgesDesign, BadgesSwitch } from './Badges'
import { BarPageCount, BarPageList, BottomBarPreview, BottomBarWidth } from './BottomBar'
import { ColorPalette } from './ColorPalette'
import { EmbeddedStyle } from './EmbeddedStyle'
import { SaveProblem } from './follow/SaveProblem'
import { SAVED_HERE, SAVED_TO_ACCOUNT, savedText } from './follow/saved'
import { HomePicture } from './home/HomePicture'
import { ContinueWatchingSwitch, HeroBannerSwitch, RowOrderChoice } from './home/HomeSettings'
import { RowOrderList } from './home/RowOrderList'
import { BlurStrengthControl, BlurStrengthNote, BlurStrengthPreview, ReduceMotionControl, ReduceTransparencyControl, SurfaceStyle } from './Effects'
import { GlassPresetControl, GlassSlider, LiquidGlassControl, LiquidGlassNote, PlayerGlassPreview } from './PlayerGlassSettings'
import { PosterSize } from './PosterSize'
import { AutoplayNextControl, HideControlsControl, PreferredQualityControl, RememberVolumeControl, SeekSecondsControl, SkipButtonsControl } from './PlayerSettings'
import { AudioLanguage, SubtitleLanguage, SubtitleMode } from './SubtitleChoosing'
import { SubtitleStyleControl } from './SubtitleDesign'

/** One setting a person can change. A row with a `control` is built and works; every other row is planned: it
    shows its default, cannot be changed, and says "Coming soon" until the feature behind it exists.
    Planned values are only a record of the default, nothing reads or saves them.
    `preview` is a PreviewStage: a picture of what the setting does with the option that is chosen now, under the row's text.
    `below` spans the row under the preview: more of a built row that needs the width, such as a list. */
/** `desc` may hold line breaks (`\n`), `**bold**` for a choice and `_italic_` for a side note. */
export type Row = { id: string; name: string; desc: string; preview?: ReactNode; below?: ReactNode } & (
  | { control: ReactNode; /** A line for a state that the setting depends on. It is under the control: one above it would push the control away from the finger
    that uses it. */ note?: ReactNode }
  | { kind: 'choice'; options: string[]; value: string }
  | { kind: 'switch'; value: boolean }
)

/** A group with `about` is a settings section of its own, with its title and `about` on the left, below the tab's section. */
/** `demo` shows the settings of the group at work, above its rows. */
export type Group = { rows: Row[]; demo?: ReactNode } & ({ title?: string; about?: never } | { title: string; about: string })
/** `lead` sits above the groups and stays in view; `Provider` wraps lead and groups so they can share state. */
export interface Tab {
  id: string; label: string; about: string; groups: Group[]; lead?: ReactNode; Provider?: ComponentType<{ children: ReactNode }>
  /** A tab with `sub` has no settings of its own: choosing it opens a second slider in the tab strip, one tab per sub. */
  sub?: Tab[]
}

const choice = (id: string, name: string, desc: string, options: string[], value = options[0]!): Row =>
  ({ id, name, desc, kind: 'choice', options, value })
const toggle = (id: string, name: string, desc: string, value: boolean): Row =>
  ({ id, name, desc, kind: 'switch', value })

/** Where things sit on each page type: one tab per page. */
export const LAYOUT: Tab[] = [
  {
    id: 'home',
    label: 'Home',
    about: 'What the Home screen shows and how its rows behave. ' + savedText(HOME_LAYOUT),
    groups: [
      {
        title: 'Rows',
        rows: [
          {
            id: 'row-continue', name: 'Continue watching', desc: 'Titles you started and did not finish. If you hide the row, kownip keeps your place in each title.',
            control: <ContinueWatchingSwitch />, preview: <HomePicture of="continue" />, below: <SaveProblem doc="home" fields={['continueWatching']} />,
          },
          {
            id: 'row-order', name: 'Row order', desc: 'Choose Custom to put the rows of Home in the order you like.',
            control: <RowOrderChoice />, preview: <HomePicture of="order" />, below: <><RowOrderList /><SaveProblem doc="home" fields={['rowOrder', 'customOrder']} /></>,
          },
        ],
      },
      {
        title: 'Collections',
        rows: [
          toggle('col-recent', 'Just added', 'The newest titles across every library you can see.', true),
          toggle('col-top', 'Top rated', 'The highest rated movies and shows you can see.', false),
          toggle('col-franchise', 'Franchises', 'Titles that belong together, such as a movie series, as a row each.', true),
          choice('col-max', 'Collections on Home', 'How many collection rows Home shows before the rest move behind “See all”.', ['3', '5', '8', 'All'], '5'),
        ],
      },
      {
        title: 'Style',
        rows: [
          { id: 'poster-size', name: 'Poster size', desc: 'How large the posters on Home and in a library are. ' + savedText(CARD_SIZE), control: <PosterSize /> },
          {
            id: 'hero', name: 'Hero banner', desc: 'A large featured title at the top of Home.',
            control: <HeroBannerSwitch />, preview: <HomePicture of="banner" />, below: <SaveProblem doc="home" fields={['heroBanner']} />,
          },
        ],
      },
    ],
  },
  {
    id: 'library',
    label: 'Library',
    about: 'How a library lists its titles and how their posters look.',
    groups: [
      {
        title: 'Posters',
        rows: [
          choice('aspect', 'Aspect ratio', 'The shape of each card.', ['Poster 2:3', 'Thumb 16:9', 'Square']),
          choice('poster-radius', 'Poster corners', 'How round the corners of a poster are.', ['Sharp', 'Soft', 'Round'], 'Soft'),
          choice('titles', 'Titles under posters', 'When a poster shows its name.', ['Always', 'On hover', 'Never']),
          choice('fallback', 'Missing artwork', 'What a title shows when it has no poster.', ['Initials', 'Gradient', 'Icon']),
        ],
      },
      {
        title: 'Overlays and hover',
        rows: [
          { id: 'badges', name: 'Badges', desc: 'Short facts on the posters of films and series, for example 4K or New. ' + savedText(BADGE_CHOICES), control: <BadgesSwitch />, preview: <BadgesDesign /> },
          toggle('progress', 'Watched and progress overlay', 'Mark finished titles and draw a bar on ones you have started.', true),
          choice('hover', 'Hover effect', 'What a poster does when you point at it.', ['None', 'Lift', 'Zoom', 'Preview'], 'Lift'),
        ],
      },
      {
        title: 'Browsing',
        rows: [
          choice('view', 'Library view', 'How a library lists its titles.', ['Grid', 'List', 'Table']),
          choice('per-row', 'Items per row', 'Fit as many as the screen allows, or keep a fixed count.', ['Auto', 'Fixed']),
        ],
      },
    ],
  },
  {
    id: 'title',
    label: 'Title',
    about: 'How a title’s own page looks: its artwork, episodes and the extras under them.',
    groups: [
      {
        title: 'Page',
        rows: [
          toggle('backdrop', 'Backdrop artwork', 'The large picture behind the title’s details.', true),
          toggle('logos', 'Prefer title logos', 'Show a title’s logo instead of plain text when it has one.', false),
          choice('episodes', 'Episode list', 'How a series lists its episodes.', ['List', 'Grid']),
        ],
      },
      {
        title: 'Below the details',
        rows: [
          toggle('cast', 'Cast and crew', 'The people in front of and behind the camera.', true),
          toggle('similar', 'Similar titles', 'A row of titles like this one, and the rest of its collection.', true),
        ],
      },
    ],
  },
]

/** The tab of Layout for the phone layout's bottom bar. A wide screen has no such bar. */
export const bottomBarTab = (tablet: boolean): Tab => ({
  id: 'bottom-bar',
  label: 'Bottom bar',
  about: 'The bar at the bottom of the screen. Home and More are always in it, and More lists every page. ' + SAVED_HERE,
  groups: [{ demo: <BottomBarPreview />, rows: [
    { id: 'bottom-bar-pages', name: 'Pages', desc: 'Tick one to three pages, and drag them into the order you like.', control: <BarPageCount />, below: <BarPageList /> },
    ...(tablet ? [{ id: 'bottom-bar-width', name: 'Width', desc: '**Compact** keeps the bar as wide as its tabs. **Full width** spreads it across the screen.', control: <BottomBarWidth /> }] : []),
  ] }],
})

/** How kownip looks outside the player: colors, text and effects. */
export const APPEARANCE: Tab[] = [
  {
    id: 'theme',
    label: 'Theme',
    about: 'Colors, text and the overall look of kownip. ' + savedText(SCHEME),
    groups: [
      {
        title: 'Color',
        rows: [
          choice('mode', 'Mode', 'Light, dark, or whichever your device is using.', ['Light', 'Dark', 'System'], 'System'),
          { id: 'accent', name: 'Color palette', desc: 'The colors of selections, links and progress, and the glow behind the glass.', control: <ColorPalette /> },
          choice('background', 'Background', 'What sits behind the glass.', ['Solid', 'Gradient', 'Artwork']),
          choice('radius', 'Corner radius', 'How round buttons, panels and cards are.', ['Sharp', 'Soft', 'Round'], 'Soft'),
        ],
      },
      {
        title: 'Text',
        rows: [
          choice('font', 'Font', 'The typeface used across kownip.', ['System', 'Inter', 'Dyslexia-friendly'], 'Inter'),
          choice('text-size', 'Text size', 'Scales all text in the app.', ['Small', 'Default', 'Large'], 'Default'),
        ],
      },
    ],
  },
  {
    id: 'effects',
    label: 'Effects',
    about: 'Glass and motion effects. ' + savedText(LOOK),
    groups: [{ rows: [
      { id: 'surface-style', name: 'Surface style', desc: 'How panels and menus look: **Glass** lets the backdrop show through. _Flat black and Original are coming._', control: <SurfaceStyle /> },
      { id: 'reduce-transparency', name: 'Reduce transparency', desc: 'Swap glass for solid surfaces. **Follow system** uses your device setting.', control: <ReduceTransparencyControl /> },
      { id: 'reduce-motion', name: 'Reduce motion', desc: 'Swap slides and zooms for quick fades. **Follow system** uses your device setting.', control: <ReduceMotionControl /> },
      { id: 'blur', name: 'Blur strength', desc: 'How much the glass blurs what is behind it. **Low** is faster on older devices.', control: <BlurStrengthControl />, note: <BlurStrengthNote />, preview: <BlurStrengthPreview /> },
    ] }],
  },
]

/** The player's own settings. They are not appearance, so they get their own page in the side rail. */
export const PLAYBACK: Tab[] = [
  {
    id: 'video',
    label: 'Video',
    about: 'The quality titles start at, and how the controls behave and look.',
    groups: [
      {
        title: 'Playback',
        rows: [
          { id: 'quality', name: 'Preferred quality', desc: 'The quality a title starts at. **Automatic** and **Original** play the file as it is when this device can. When the server must convert it, Automatic picks a resolution that the server keeps up with. The player’s menu changes it for one title.', control: <PreferredQualityControl /> },
          { id: 'autoplay-next', name: 'Play next episode', desc: 'Start the next episode by itself when one ends. When off, the player offers it and waits for you.', control: <AutoplayNextControl /> },
        ],
      },
      {
        title: 'Controls',
        about: 'When the player’s controls show and what they offer.',
        rows: [
          { id: 'hide-controls', name: 'Hide controls after', desc: 'How long the controls stay up when you stop moving. **Never** keeps them up.', control: <HideControlsControl /> },
          { id: 'seek-seconds', name: 'Seek interval', desc: 'How many seconds the skip buttons and double-tap jump.', control: <SeekSecondsControl /> },
          toggle('thumbs', 'Seek thumbnails', 'Preview frames when you hover the progress bar.', true),
          { id: 'skip-buttons', name: 'Skip intro button', desc: 'Offer a button to jump past an intro, a recap or the credits.', control: <SkipButtonsControl /> },
        ],
      },
      {
        title: 'Glass buttons',
        about: 'How much of the film shows through the player’s buttons. ' + savedText(PLAYER_GLASS),
        demo: <PlayerGlassPreview />,
        rows: [
          { id: 'liquid-glass', name: 'Liquid glass', desc: 'The buttons bend and blur the film behind them. When off, they are plain glass.', control: <LiquidGlassControl />, note: <LiquidGlassNote /> },
          { id: 'glass-preset', name: 'Preset', desc: 'Sets all the values below at once. **Balanced** is the default.', control: <GlassPresetControl /> },
          { id: 'glass-transparency', name: 'Transparency', desc: 'How clear the buttons are. The icons keep a thin dark edge, so you can read them on a bright film.', control: <GlassSlider label="Transparency" field="transparency" /> },
          { id: 'glass-blur', name: 'Blur', desc: 'How soft the film is behind a button.', control: <GlassSlider label="Blur" field="blur" /> },
          { id: 'glass-bending', name: 'Edge bending', desc: 'How far the edge of a button bends the film, as a lens does.', control: <GlassSlider label="Edge bending" field="bending" /> },
          { id: 'glass-light', name: 'Edge light', desc: 'How bright the light on the edge is.', control: <GlassSlider label="Edge light" field="light" /> },
          { id: 'glass-shadow', name: 'Shadow', desc: 'How dark the shadow around a button is.', control: <GlassSlider label="Shadow" field="shadow" /> },
        ],
      },
    ],
  },
  {
    id: 'audio',
    label: 'Audio',
    about: 'Which sound track plays, and the volume it starts at.',
    groups: [
      {
        rows: [
          { id: 'audio-lang', name: 'Preferred language', desc: 'The audio language to prefer when a title has more than one. **Original** is the language the title was made in.', control: <AudioLanguage /> },
          { id: 'remember-volume', name: 'Remember volume', desc: 'Start each title at the volume you last used on this device.', control: <RememberVolumeControl /> },
        ],
      },
    ],
  },
  {
    id: 'subtitles',
    label: 'Subtitles',
    about: 'Whether subtitles show, and how they are drawn.',
    groups: [
      {
        title: 'Style',
        rows: [
          { id: 'sub-style', name: 'Subtitle style', desc: 'Font, size, color, edge and position. Pick a ready-made look or design your own, with a live preview. ' + savedText(SUBTITLE_STYLE), control: <SubtitleStyleControl /> },
        ],
      },
      {
        title: 'Choosing',
        rows: [
          { id: 'sub-mode', name: 'Show subtitles', desc: 'When subtitles turn on by themselves. Until you choose, the server decides. ' + SAVED_TO_ACCOUNT, control: <SubtitleMode /> },
          { id: 'sub-lang', name: 'Preferred language', desc: 'The subtitle language to prefer. Requires **Show subtitles** to be set to Foreign audio or Always.', control: <SubtitleLanguage /> },
        ],
      },
      {
        title: 'Embedded subtitles',
        rows: [
          {
            id: 'sub-override', name: 'Override Embedded Styling',
            desc: 'Some subtitle files (ASS and SSA) bring their own fonts, colors and positions.\n_Picture subtitles (PGS, VobSub) can’t be restyled._',
            control: <EmbeddedStyle />,
          },
        ],
      },
      {
        title: 'Rendering',
        rows: [
          choice(
            'sub-burn', 'Burn subtitles into the video',
            'The server draws the subtitles onto the picture, so they look the same on every device, whatever it can render.\nThe cost is on your server: the video is transcoded for that stream, which uses more CPU or hardware encoding and cannot play directly.\n**When needed** does this only if a device cannot draw your style exactly; a device that can will always draw it itself.',
            ['Never', 'When needed', 'Always'], 'When needed',
          ),
        ],
      },
    ],
  },
]

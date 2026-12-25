import { useCallback, useEffect, useMemo, useState } from 'react'
import { defineKey, readStored, subscribeStored, writeStored } from '../storage'
import { STORAGE_KEYS } from '../storageKeys'
import { SUBTITLE_PRESET_TABLE } from './presets'
import { DEFAULT_SUBTITLE_STYLE, normalizeOverrides, resolveStyle, type SubtitleOverrides, type SubtitleStyle } from './style'

/** What is stored: the preset and overrides of the account default, and an optional layer for this device. */
export interface SubtitleStyleLayers {
  version: 1
  preset: string
  account: SubtitleOverrides
  /** `null` means this device follows the account default. */
  device: SubtitleOverrides | null
}

export const EMPTY_LAYERS: SubtitleStyleLayers = { version: 1, preset: DEFAULT_SUBTITLE_STYLE.preset, account: {}, device: null }

type MaybePromise<T> = T | Promise<T>

/** Where the layers live. Either method may be async, so a server can back it later. */
export interface SubtitleStyleStore {
  get(): MaybePromise<SubtitleStyleLayers>
  put(layers: SubtitleStyleLayers): MaybePromise<void>
  /** Calls `fn` when the layers change somewhere else (another tab, or the preference that follows the user). Returns how to stop. */
  subscribe?(fn: () => void): () => void
}

export function normalizeLayers(raw: unknown): SubtitleStyleLayers {
  if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) return EMPTY_LAYERS
  const r = raw as Record<string, unknown>
  const preset = typeof r.preset === 'string' && r.preset.length > 0 && r.preset.length <= 64 ? r.preset : EMPTY_LAYERS.preset
  return {
    version: 1,
    preset,
    account: normalizeOverrides(r.account),
    device: r.device == null ? null : normalizeOverrides(r.device),
  }
}

export const SUBTITLE_STYLE = defineKey<SubtitleStyleLayers>(STORAGE_KEYS.subtitleStyle, EMPTY_LAYERS, normalizeLayers)

/**
 * Both layers are kept in this browser. The account layer (preset and overrides) also follows the user to other devices
 * (moss key `subtitle-style`, see `preferences/follow/` in the app); the device layer stays here.
 */
export const localSubtitleStyleStore: SubtitleStyleStore = {
  get: () => readStored(SUBTITLE_STYLE),
  put: (layers) => writeStored(SUBTITLE_STYLE, layers),
  subscribe: (fn) => subscribeStored(SUBTITLE_STYLE, fn),
}

/** resolve = merge(preset, account overrides, device overrides). A preset this version does not know (a newer app saved it) reads as
    the default. */
export function resolveLayers(layers: SubtitleStyleLayers): SubtitleStyle {
  const base = SUBTITLE_PRESET_TABLE[layers.preset] ?? DEFAULT_SUBTITLE_STYLE
  return { ...resolveStyle(base, layers.account, layers.device), preset: base.preset }
}

const isPromise = <T,>(v: MaybePromise<T>): v is Promise<T> => typeof (v as Promise<T>)?.then === 'function'

export interface UseSubtitleStyle {
  /** The style to draw: preset, account overrides and device overrides merged. */
  style: SubtitleStyle
  layers: SubtitleStyleLayers
  /** False while an async store is still answering; `style` is the default until then. */
  ready: boolean
  /** Switch preset and drop the account overrides (except the file-styling choice), so the preset shows as designed. */
  setPreset(id: string): void
  /** Change account-default fields (merged into the existing overrides). */
  setAccount(patch: SubtitleOverrides): void
  /** Change this device's fields; `null` goes back to following the account default. */
  setDevice(patch: SubtitleOverrides | null): void
  reset(): void
}

/** The look is the account overrides without the one that is not part of it: whether a file's own styling is overridden. */
export const hasCustomLook = (account: SubtitleOverrides): boolean => Object.keys(account).some((k) => k !== 'overrideEmbedded')

/** What survives a new preset or a reset: the file-styling choice is a separate setting, not part of a look. */
const keepFileChoice = (account: SubtitleOverrides): SubtitleOverrides =>
  account.overrideEmbedded === undefined ? {} : { overrideEmbedded: account.overrideEmbedded }

const mergeOverrides = (a: SubtitleOverrides, b: SubtitleOverrides): SubtitleOverrides => ({
  ...a, ...b, ...(a.background || b.background ? { background: { ...a.background, ...b.background } } : {}),
})

export function useSubtitleStyle(store: SubtitleStyleStore = localSubtitleStyleStore): UseSubtitleStyle {
  const [state, setState] = useState<{ layers: SubtitleStyleLayers; ready: boolean }>(() => {
    const first = store.get()
    return isPromise(first) ? { layers: EMPTY_LAYERS, ready: false } : { layers: normalizeLayers(first), ready: true }
  })

  useEffect(() => {
    const first = store.get()
    if (!isPromise(first)) return
    let live = true
    first.then((l) => live && setState({ layers: normalizeLayers(l), ready: true }), () => live && setState({ layers: EMPTY_LAYERS, ready: true }))
    return () => { live = false }
  }, [store])

  // The layers changed elsewhere (another tab, another device): show them.
  useEffect(() => {
    if (!store.subscribe) return
    return store.subscribe(() => {
      const next = store.get()
      if (isPromise(next)) return
      const layers = normalizeLayers(next)
      setState((s) => (JSON.stringify(s.layers) === JSON.stringify(layers) ? s : { layers, ready: true }))
    })
  }, [store])

  const update = useCallback((next: (l: SubtitleStyleLayers) => SubtitleStyleLayers) => {
    setState((s) => {
      const layers = next(s.layers)
      Promise.resolve().then(() => store.put(layers)).catch(() => { /* a failed save keeps the change for this visit */ })
      return { layers, ready: true }
    })
  }, [store])

  return useMemo(() => ({
    style: resolveLayers(state.layers),
    layers: state.layers,
    ready: state.ready,
    // Choosing a preset replaces the tweaks made on the one before; changes made after it sit on top.
    setPreset: (preset) => update((l) => ({ ...l, preset, account: keepFileChoice(l.account) })),
    setAccount: (patch) => update((l) => ({ ...l, account: mergeOverrides(l.account, patch) })),
    setDevice: (patch) => update((l) => ({ ...l, device: patch === null ? null : mergeOverrides(l.device ?? {}, patch) })),
    reset: () => update((l) => ({ ...EMPTY_LAYERS, account: keepFileChoice(l.account) })),
  }), [state, update])
}

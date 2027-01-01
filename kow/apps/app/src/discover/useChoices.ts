import type { DiscoverTopic } from '@kow/shared'
import { useFollowed } from '../preferences/follow/useFollowed'
import { DISCOVER_CHOICES, topicKey, type View } from './topics'

const NONE: readonly DiscoverTopic[] = []

/** What the person pinned, in their order, and the view they chose. */
export function useChoices(): { pins: readonly DiscoverTopic[]; view: View; known: boolean; toggle: (topic: DiscoverTopic) => void; show: (view: View) => void } {
  const { choices, known, change } = useFollowed(DISCOVER_CHOICES)
  const toggle = (topic: DiscoverTopic) => change((now) => {
    const pinned = now.pinned ?? []
    const others = pinned.filter((pin) => topicKey(pin) !== topicKey(topic))
    return { pinned: others.length < pinned.length ? others : [...pinned, topic] }
  })
  return { pins: choices?.pinned ?? NONE, view: choices?.view ?? 'bands', known, toggle, show: (view) => change(() => ({ view })) }
}

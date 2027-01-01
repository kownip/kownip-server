import type { DiscoverTopic } from '@kow/shared'
import { useFollowed } from '../preferences/follow/useFollowed'
import { DISCOVER_CHOICES, topicKey } from './topics'

const NONE: readonly DiscoverTopic[] = []

/** What the person pinned, in their order. */
export function usePins(): { pins: readonly DiscoverTopic[]; known: boolean; toggle: (topic: DiscoverTopic) => void } {
  const { choices, known, change } = useFollowed(DISCOVER_CHOICES)
  const toggle = (topic: DiscoverTopic) => change((now) => {
    const pinned = now.pinned ?? []
    const others = pinned.filter((pin) => topicKey(pin) !== topicKey(topic))
    return { pinned: others.length < pinned.length ? others : [...pinned, topic] }
  })
  return { pins: choices?.pinned ?? NONE, known, toggle }
}

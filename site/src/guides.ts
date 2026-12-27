export const topics = ['start', 'profiles', 'routing', 'diagnostics', 'capture', 'automation', 'build'] as const
export type Topic = typeof topics[number]

export function guidePath(topic: Topic) {
  return topic === 'start' ? '/docs/' : `/docs/${topic}/`
}

export function guidePaths() {
  return topics.map(topic => ({
    params: { topic: topic === 'start' ? undefined : topic },
    props: { topic },
  }))
}

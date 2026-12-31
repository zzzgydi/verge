import { guidePath, topics } from '../guides'
import type { APIRoute } from 'astro'

export const GET: APIRoute = ({ site }) => {
  const paths = ['/', '/privacy/', '/desktop-privacy/', '/code-signing/', ...topics.map(guidePath)]
  const urls = ['', '/en'].flatMap(prefix =>
    paths.map(path => `<url><loc>${new URL(prefix + path, site)}</loc></url>`)
  )
  return new Response(`<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${urls.join('\n')}
</urlset>`, { headers: { 'Content-Type': 'application/xml' } })
}

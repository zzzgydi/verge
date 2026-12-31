# Verge website

The site at [useverge.app](https://useverge.app) uses Astro static output, React and TypeScript. The Chinese home page is at `/`, English at `/en/`. Both languages include a user guide at `/docs/` and `/en/docs/`. The site renders React components at build time. It never connects to the desktop client.

## Develop

Run from `site/` with pnpm 11.21.0. The project pins Node 24.24.0 through pnpm's runtime support.

```sh
pnpm install --frozen-lockfile
pnpm dev
```

Run `pnpm check` for type diagnostics, `pnpm build` to generate `dist/` and `pnpm preview` to serve the production build locally.

## Cloudflare Pages

Publish only **site/dist/**. The repository's top-level `dist/` is for the desktop app. The website needs no Cloudflare adapter, server runtime, Pages Functions, Workers, database, API keys or environment secrets.

Choose one project setup. A Direct Upload project cannot later be switched to Git integration in place.

- [Direct Upload](https://developers.cloudflare.com/pages/get-started/direct-upload/). Build locally, then upload the contents of `site/dist/` to a Pages project. The folder or an archive should have `index.html` at its root.
- [Git integration](https://developers.cloudflare.com/pages/configuration/build-configuration/). Select Pages, set the root directory to `site`, build command to `pnpm build`, and output directory to `dist`. Set `PNPM_VERSION=11.21.0` and `NODE_VERSION=24.24.0` in the build environment. If you filter builds by path, include `site/**`, `docs/code-signing*.md` and `docs/desktop-privacy*.md`. Both policy pages use the same Markdown sources as the repository.

Verify the Pages preview, including `/en/`, a guide deep link, the theme switch and a missing URL. Then add `useverge.app` under [Custom domains](https://developers.cloudflare.com/pages/configuration/custom-domains/) on the Pages project in the account holding the zone. The apex domain must be associated with the project before directing traffic to it.

## Website analytics

Only `https://useverge.app` loads Google Analytics 4, on the home page and guides after an explicit opt-in. The bilingual privacy pages (`/privacy/` and `/en/privacy/`) let visitors change that choice without loading Google Analytics. Local previews, other origins and the 404 page stay untracked. The public measurement ID in `src/analytics.ts` needs no API secret.

Keep enhanced measurement off for this stream. In addition to standard page and session events, the site sends `file_download` with the package filename for download clicks and `github_click` for other GitHub links. Neither confirms a completed download or installation. Verify that no Google tag loads before consent, that each click is counted once, and that declining on the privacy page clears the site's GA cookies.

## Content

- Deploy updated download links **after** the matching stable release is published. Before uploading the static site, verify that the `releases/latest/download/` links in `src/components/GetVerge.astro` resolve to the intended release. Keep the list in sync with `../scripts/release_assets.py`. The macOS ZIP is reserved for the in-app updater. Link optional Linux formats through the release page.
- Brand files in `public/` are snapshots of `../assets/branding/{app-icon,logo}.svg`. To refresh the social and touch icon, run `rsvg-convert -w 512 -h 512 public/app-icon.svg > public/app-icon.png`.
- The light and dark screenshots in `public/overview-*.webp` use example values. Sanitize the underlying image before adding it to the project. Remove identifying data, connection details and metadata from both variants.
- Edit the paired Markdown files in `src/guides/zh/` and `src/guides/en/`. The order in `src/guides.ts` drives the navigation, page routes and sitemap. Use a short `title` and a one-sentence `description` in frontmatter. Level-two headings populate the page outline.

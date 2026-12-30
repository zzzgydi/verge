const measurementId = 'G-CP5BTT4249'
const preference = 'verge.websiteAnalytics'

function startAnalytics() {
  const dataLayer: IArguments[] = []
  function gtag(..._args: unknown[]) {
    dataLayer.push(arguments)
  }
  Object.assign(window, { dataLayer, gtag })
  gtag('consent', 'default', {
    analytics_storage: 'granted',
    ad_storage: 'denied',
    ad_user_data: 'denied',
    ad_personalization: 'denied',
  })
  // Apply these defaults before Google initializes the first page view and cookies.
  gtag('set', {
    allow_google_signals: false,
    allow_ad_personalization_signals: false,
    cookie_domain: 'none',
    page_location: location.origin + location.pathname,
    page_referrer: document.referrer ? new URL(document.referrer).origin : '',
  })
  gtag('js', new Date())
  gtag('config', measurementId)
  const tag = document.createElement('script')
  tag.async = true
  tag.src = 'https://www.googletagmanager.com/gtag/js?id=' + measurementId
  document.head.append(tag)

  document.addEventListener('click', event => {
    const link = event.target instanceof Element && event.target.closest('a')
    if (!link || link.hostname !== 'github.com') return
    const link_url = link.origin + link.pathname
    if (link.dataset.download) {
      gtag('event', 'file_download', { link_url, file_name: link.dataset.download })
    } else {
      gtag('event', 'github_click', { link_url })
    }
  })
}

function setupAnalytics() {
  const panel = document.querySelector<HTMLElement>('#analytics')!
  const settings = panel.classList.contains('settings')
  let choice: string | null
  try {
    choice = localStorage.getItem(preference)
  } catch {
    // Leave analytics off if site storage is blocked.
    return
  }

  function render() {
    panel.hidden = !settings && choice !== null
    if (!settings) return
    for (const label of panel.querySelectorAll<HTMLElement>('[data-state]')) {
      label.hidden = label.dataset.state !== (choice ?? 'unset')
    }
    for (const button of panel.querySelectorAll('button')) {
      button.setAttribute('aria-pressed', String(button.value === choice))
    }
  }

  panel.addEventListener('click', event => {
    if (!(event.target instanceof HTMLButtonElement)) return
    choice = event.target.value
    try {
      localStorage.setItem(preference, choice)
    } catch {
      // Do not enable tracking if the browser cannot save the choice.
      panel.hidden = true
      return
    }
    render()
    if (choice === 'deny') {
      for (const name of ['_ga', '_ga_' + measurementId.slice(2)]) {
        document.cookie = name + '=; Max-Age=0; Path=/'
      }
    } else if (!settings) {
      startAnalytics()
    }
  })

  // Recheck consent in other tabs and when restoring a cached page.
  function refreshChoice() {
    if (localStorage.getItem(preference) === choice) return
    // Suppress the engagement event normally sent when leaving the page.
    Object.assign(window, { ['ga-disable-' + measurementId]: true })
    location.reload()
  }
  window.addEventListener('storage', event => {
    if (event.key === preference || event.key === null) refreshChoice()
  })
  window.addEventListener('pageshow', event => {
    if (event.persisted) refreshChoice()
  })
  render()
  if (choice === 'allow' && !settings) startAnalytics()
}

if (location.origin === 'https://useverge.app') setupAnalytics()

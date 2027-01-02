---
title: Quick start
description: Set up a browser connection through Verge, then check which rule and node handled your request.
---

## Install Verge

[Download a package](/en/#get) for your system and processor. Choose x64 for Intel or AMD, or ARM64 for ARM devices. You can also [build from source](/en/docs/build/).

- **macOS 15+ (Apple Silicon)** — Open the DMG and drag `Verge.app` into Applications before launching it.
- **Windows** — Use Setup for a per-user installation, or extract the entire ZIP and run `verge-gpui.exe`. Keep the bundled folders together. Windows builds are [currently unsigned](/en/code-signing/).
- **Linux** — Official builds target Ubuntu 24.04 and require glibc 2.39 or later. Extract the tar.gz and run `./verge-gpui` in the extracted folder. To add a desktop entry, choose **Install for this user** in **Settings → About** or run `./verge-gpui --install-for-user`.

On Windows, to start Verge without opening the main window, go to **Settings → General** and turn on **Launch at Login**, then **Start in System Tray**. Click the tray icon or launch Verge manually to open the window.

## Import and activate the profile

Verge does not supply proxy nodes. Bring a Clash or Mihomo profile and click **Import Profile** in **Profiles → List**. Subscription URLs can contain credentials. Keep them private.

- **Remote URL**. Enter a display name, subscription URL and update interval in seconds. You can also set a custom User-Agent.
- **Local file**. Choose a YAML file or paste its contents, check the display name and click **Import**.

Only have a node URI? [Compose a profile from the Node Pool](/en/docs/profiles/) first.

Select your profile in **My Profiles** and click **Set as Active**. Open **Overview** and check that the profile name is correct and the core says **Running**.

## Choose a node

1. In **Overview**, select **Rule** mode.
2. Open **Proxies** and find the manual group for everyday browsing. Group names depend on your profile.
3. Click **Test group**. Once the results appear, choose a responsive node or click **Fastest**.
4. Return to **Overview** and turn on **System Proxy**. Leave TUN off for now.

## Check the browser’s route

Open **Connections**. In your browser, visit a site that your profile should send through a proxy. Back in Verge, search for its domain and select the connection to see the rule and outbound node.

`DIRECT` means that connection went straight to the destination. If you expected a proxy, enter the domain in **Test → Route Probe** to see which rule determined the route.

- No connection or the page won’t load? Follow the [troubleshooting guide](/en/docs/diagnostics/).
- Your browser works but another app ignores the proxy? Compare [System Proxy and TUN](/en/docs/routing/).

## Check for app updates

In **Settings → About**, click **Check for Updates**. The default channel offers stable releases. Turn on **Beta channel** to include betas and release candidates. If you switch back, Verge waits for a newer stable release.

Save your edits and any capture data you need. Clicking **Update now** downloads and verifies the package, installs it and restarts Verge. Proxying stops briefly, and some traffic may connect directly while TUN is paused. Check the active profile, System Proxy and TUN after the restart.

---
title: Quick start
description: Set up a browser connection through Verge, then check which rule and node handled your request.
---

## Get a profile

Verge does not supply proxy nodes. You’ll need a Clash or Mihomo subscription URL or a local YAML file. Treat subscription links like passwords and keep them out of screenshots and public posts.

If you haven’t installed Verge, check [how to get it](/en/#get) or [build from source](/en/docs/build/).

- **macOS**. Drag `Verge.app` into Applications and open it.
- **Windows and Linux**. Extract the full archive and keep its folders together. Launch `verge-gpui.exe` on Windows or run `./verge-gpui` from the extracted folder on Linux.

## Import and activate the profile

Go to **Profiles → Import Profile**. Choose the option that matches what you have.

- **Remote URL**. Enter a display name, subscription URL and update interval in seconds. You can also set a custom User-Agent.
- **Local file**. Choose a YAML file or paste its contents, check the display name and click **Import**.

Click **Set as Active** on the new profile card. Open **Overview** and check that the profile name is correct and the core says **Running**.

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

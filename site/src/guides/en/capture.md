---
title: Traffic capture
description: Inspect a response from your own test API by capturing a single request and checking its status, body and timing.
---

## Check the capture component

Proxying uses Mihomo. Verge includes `verge-tapd` and starts it on demand. You do not need the Verge Tap desktop app. Check Verge Tap under **Settings → Cores**. If it’s missing, check for updates. If there’s no build for your platform, you can [bundle a local copy when building Verge](/en/docs/build/).

## Limit capture to your target

1. Select **Rule** mode in **Overview**. Check that your test app sends requests through System Proxy or TUN.
2. In **Settings → MitM**, select **Targeted**.
3. Click **Configure** next to **Capture Targets & Rules**. Under **Target Domains**, enter only hosts you’re authorized to debug, one per line. Save your changes.
4. Check the routing view in **MitM** for bypasses or rule conflicts. Confirm the scope, then click **Start Capture**.

Only capture traffic on your own devices or in an authorized test environment. Use a test account to avoid collecting unrelated personal data.

## Read an HTTPS response

Plain HTTP needs no certificate. To inspect HTTPS, start capture once, then open **Settings → MitM**. Verify that the root certificate is the one Verge generated on this device before trusting it. This changes your system’s trust settings.

Send the request again. Filter the flow list by domain and select the request to inspect the response status, body and timing. For SSE and WebSocket connections, you can also inspect individual events or messages.

If an app rejects the certificate, stop capture or add its domain to the bypass list. Bypassed HTTPS traffic stays encrypted.

## When you’re done

Click **Stop Capture** and check that the app connects normally. Clear stored flows you no longer need. If you’re finished debugging HTTPS, remove or untrust the root certificate in the system certificate manager.

Headers, bodies and copied cURL commands can contain session data. Remove sensitive values before sharing any of them.

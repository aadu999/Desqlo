# One computer, one Server window

This guide covers the development build for Mac and Linux desktops. The public installer still selects 0.5.0. With an integrated archive, run `sh install.sh 6` as a regular user to install Server with its built-in host. Use `sh install.sh 5` to preserve an existing desktop installation and its launchers. Neither command starts sharing. An installation with both launchers can use either window to share the computer, one at a time.

## Choose what to share

- **Manage other computers only.** Start Server and open the dashboard. The gateway computer can stay off the list of shared screens. Install Agent on each [additional computer](#add-more-computers).
- **Reach this desktop.** Use **Gateway → Share this computer** to open the local sharing controls. Confirm **Share view only** when ready. With this integrated build you can do both jobs in the Server window.

## First connection

1. Open **Server** on the computer you want to reach. On first launch, create the admin password in **Account**. Keep it private.
2. Pick your network before pairing a browser. For a local preview select **Gateway → Start server**, then **Open dashboard**. For access without home port forwarding, use [Anywhere](anywhere.md) with your own public relay. For a direct connection follow [Direct HTTPS](direct-https.md), then choose **Direct HTTPS → Share this PC** from a stopped gateway. This starts view-only sharing and enables Dashboard QR when the certificate loads. For an existing HTTPS proxy use [Reverse proxy](duckdns.md). Cloudflare remains available for a managed tunnel or temporary testing.
3. If you want to share the gateway computer and have only started its server, use **This computer → Share view only**. Enrollment happens locally. On Mac, grant Screen Recording to the app that starts capture, and Accessibility only if you want input control. Confirm these before relying on a remote connection.
4. On the viewer, open the HTTPS address in a browser. A localhost address works only on the gateway itself. Sign in and choose **Connect**. Compare the entire fingerprint with **This computer → Fingerprint** before trusting it.

![The Server window sharing its own desktop in view-only mode](images/server-this-computer.png)

## Dashboard controls

In **Gateway**, the controls change with server status.

| Status | Action |
| --- | --- |
| Stopped | Choose **Start server** to use the displayed loopback port. If a new setup needs a different port, choose **Edit port**, enter an unused port from 1024 through 65535, then choose **Start server**. |
| Running | Choose **Open dashboard** or **Stop server**. If the browser fails to open, use the address shown in Server. Check **Activity log** for errors. |

Keep the original port for existing pairings. The app rejects a port change for a computer paired locally through Server. Changing the port of a localhost dashboard also changes the browser origin. On Mac, **Cancel edit** restores the previous port. On Linux, **Hide port** collapses the field. Check the value before starting.

## Unlock input and Aether

Disconnect the viewer and copy **Operator key** from its device card. Stop sharing in **This computer** before showing private setup information. Open **Browser MFA** in Server, paste the code, choose **Pair browser** and compare the four groups. Scan the QR locally with your authenticator and verify the current code. One browser can be paired at a time. Revoke the previous browser only when deliberately replacing it.

For control only, leave the task fields empty. To run reviewed tasks, enter a dedicated project folder, a trusted executable directory outside the project, and an allowlist such as `codex`. Leave **Installs** empty to block remote installs. Choose **Start with MFA**. Use **Unlock control** with a fresh code in the paired browser. A new hostname or browser profile requires a new pairing.

Closing the viewer leaves confirmed jobs on the running host. Stopping the host or quitting Server ends locally managed sessions and clears in-memory job history. Save important results first. **This computer → Stop sharing** leaves the dashboard online. **Direct HTTPS → Stop HTTPS** ends that gateway too.

## Add more computers

1. Stop local screen sharing before displaying a private code. In **Gateway → Add another computer**, leave **Name (optional)** empty to generate a label such as `Computer 3f82a9b0c1`, or enter a recognizable name up to 80 bytes. The generated label uses random digits and letters, independent of the gateway hostname.
2. Choose **Create pairing code** and confirm locally. Check the label shown with the code. Keep the code private.
3. Install only Agent on the other computer. In **Enroll**, enter the trusted HTTPS gateway address and the one-use code, then choose **Pair this computer** within five minutes. A localhost address would point to the other computer itself.
4. Close the code, resume any stopped sharing and compare fingerprints separately. Device enrollment and browser MFA are separate steps.

**Advanced controls** opens the host settings from the same installation for tool setup, FreeHand and supported Linux workspaces. Stop the local host first. If another launcher owns a running session, stop it in that launcher only when ready.

## What travels directly?

With Server on the shared computer and Direct HTTPS enabled, your browser connects straight to that computer. Its host connects over loopback. When you join a different computer to Server using Agent, Server relays the encrypted session. See [network setup and limits](direct-https.md).

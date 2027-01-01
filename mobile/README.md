# DevCat Mobile

A remote control for DevCat on your computer: watch AI agents (and get told when they finish or need you), start new chats, follow and answer DevCat Agent chats (the same conversation view as the desktop: steps, approvals, questions) and Claude Code as a chat too (with any of its accounts; a terminal is still an option), browse, preview and edit project files, browse and edit databases and Redis, switch VPNs and tunnels, and look after Kubernetes, from your phone.

Files (the **Files** tab, or **Browse files** in an agent's menu) uploads and downloads files, and copies a file's path relative to the project (⋯ menu) to paste into an agent's chat. It can't open folders with keys or credentials (`~/.ssh`, `~/.aws`, `~/.kube`, …) or DevCat's own data.

Git (**Tools → Git**, the branch button in **Files**, or **Changes & commit** in an agent's menu) shows what changed in a project with each file's diff, commits the files you tick, and pushes the branch to the branch of the same name. It never forces a push and never discards changes. DevCat on the computer must have the Git page's commands (the release after 0.41.0).

There's no DevCat server and no account. The phone talks to DevCat on your computer, encrypted end to end with keys created when you pair: **directly** on the same network, and from any other network (mobile data, another Wi-Fi) through a **relay**, switching to a direct path when the networks allow it (like RustDesk). The relay only forwards encrypted packets. By default these are [iroh](https://iroh.computer)'s free public relays; DevCat → 📱 → **Reach from other networks** can point at your own [iroh-relay](https://github.com/n0-computer/iroh/tree/main/iroh-relay) or turn relays off. Connection profiles and passwords stay on the computer; the phone only keeps its own key and the list of computers it paired with.

```
Phone (app or browser) ──QUIC, encrypted──► DevCat on the computer ──► databases, Redis, VPNs, clusters, agents
        │   same network: direct              ▲         │
        └── elsewhere: via the relay ─────────┘         │
ntfy app on the phone ◄──── push "finished / needs you" ┘  (optional, via ntfy.sh or your own ntfy server)
```

## Using it

1. On the computer: DevCat → **📱** (title bar, next to ☕) → turn **Remote access** on → **Show pairing code**.
2. Point the phone's **camera** at the QR code. It opens DevCat in the phone's browser:
   - **Open in DevCat app** hands the pairing to the app (tick "Always" to skip this page next time), or
   - **Continue in browser** pairs this browser; nothing to install.
   In the app you can also **Scan QR code** or paste the link.
3. On the computer: click **Allow** (full access or read-only).

### App or browser

Both have the same screens. With relays on, the QR code opens the browser version on GitHub Pages
(`https://catlyn-lab.github.io/DevCat/`, over HTTPS). It reaches the computer through the relay with an iroh endpoint
compiled to WebAssembly (`mobile/web-iroh`), speaking the same protocol as the app, so it works on any network.
The pairing details are in the part of the link after `#`, which browsers never send to the page's server.

With relays off, the QR code opens the copy served by DevCat on the computer (TCP, same port number as the app's
UDP), which encrypts every message with a key from the QR code (protocol: `crates/remote-proto/src/web.rs`). That
page is plain HTTP, so someone who controls the Wi-Fi could alter it; the app has no such gap. Browsers also can't scan
codes in the page (use the camera app) or show notifications (use ntfy). DevCat → 📱 → **Allow phone browsers**
turns the browser version off.

Notifications: DevCat → 📱 → **Notifications**, install the free **ntfy** app and subscribe to the topic shown there. The app's **More → Notifications** has the same steps.

Both apps have a **Help** section for the usual problems (offline computer, firewall prompt, phone VPN, public address).

### Reaching the computer from outside the network

Nothing to do with relays on (the default): pair and use it anywhere. Without relays, forward the port shown in DevCat → 📱 (47100 by default; **UDP** for the app, **TCP** for browsers) on your router to the computer, enter your public IP or host name as **Public address** there, and pair again (or add the address in the app under More → Computer settings). Only paired phones are let in.

### Your bots

**Chats → Your bots** has the bots of each project: what they do now, what they need from you, their chats with
pictures and files, and the details of each task. With full access you can write to them, answer, stop and pause them.
How a bot is set up (accounts, rules, Telegram) is changed on the computer. **More → Notifications → Your bots** says what
you're notified of: every message, only when a bot needs you, or nothing.

### Claude Code sessions

A Claude Code session in a terminal opens as a chat, read from its transcript; **Screen** shows the terminal. A step that
runs shows how long, and while Claude Code works its status line and newest lines from the terminal show under the chat:
the transcript only gets a message or a result once it's complete. A message
sent while Claude Code works shows at once on the phone that sent it, and as part of the session once Claude Code has
read it (a computer with an older DevCat doesn't send it: it's then only on that phone, until the chat is closed).

A session that started sub-agents has a row for them under the chat. Each one opens as a read-only chat that follows it,
also from the card of the step that started it. Nothing can be sent to a sub-agent from the phone. The computer needs a
DevCat new enough to list them.

### Other coding agents

The Chats tab lists every terminal that runs a coding agent (Antigravity, Codex, opencode, Cursor…), not only Claude
Code. A plain shell stays in the Terminal tab.

**Antigravity** (`agy`), **Codex** and **opencode** terminals on the computer open as a chat too, with **Screen**
beside it. Their menus show as buttons, and DevCat tells you when they finish or ask. The computer reads each agent's
own log for the chat. It needs a DevCat new enough to do that: with an older one, the terminal opens as its screen.
Terminals on SSH hosts show their screen only. Other agents show their screen.

The chat is there for an open terminal only. When the terminal ends, the phone keeps the chat that it showed. After you
undo or rewind in the agent (`/undo` in opencode, Esc Esc in Codex, `/rewind` in `agy`), the chat shows what the agent
has now. For `agy`, that is after your next message.

**Stop the answer** sends Esc (two presses for opencode). **Add image** gives the picture to Claude Code, `agy`, Codex and
opencode. Other programs get the path of the file, and the phone says so.

- **Antigravity**: the conversation comes from the log that `agy` holds open. On Windows that can't be read, so DevCat
  takes the newest conversation of that folder, and shows no chat while it can't tell two terminals apart.
- **Codex**: the session comes from the files that `codex` holds open. DevCat starts it with `--no-daemon` for that. A
  `codex` that you connect to a server (`--remote`) shows its screen. On Windows Codex shows its screen (its status
  and notifications still work).
- **opencode**: a plugin that DevCat loads into the terminal says which session is on screen. If you set
  `OPENCODE_TUI_CONFIG` yourself, DevCat leaves it, and the terminal shows its screen. A step shows in the chat once
  it has started, and a message once it is written out.

A session of another folder (picked with the agent's own resume) shows as the screen.

## Building

The frontend is `mobile/src` (React, built by `mobile/vite.config.ts`); the native side is `mobile/src-tauri` (Tauri 2). Both share the wire protocol in `crates/remote-proto` with the desktop app (`src-tauri/src/remote`).

The browser version is the same frontend built with `pnpm mobile:web` (→ `mobile/dist-web`, with `mobile/src/web` standing in for the Tauri APIs); the desktop build embeds it (`src-tauri/build.rs`). `pnpm mobile:check-crypto` checks the browser crypto against the Rust known answer.

The hosted version (GitHub Pages, `.github/workflows/pages.yml`): `mobile/web-iroh/build.sh` (WebAssembly; needs `rustup target add wasm32-unknown-unknown`, `rustup component add llvm-tools` on macOS, and `wasm-bindgen-cli` matching `mobile/web-iroh/Cargo.lock`), then `pnpm mobile:hosted` (→ `mobile/dist-hosted`). To try it against the demo host: `DEVCAT_DEMO_RELAY=public DEVCAT_DEMO_PAGE=http://127.0.0.1:8090/ cargo run --example remotedemo` and serve `mobile/dist-hosted` on port 8090. `DEVCAT_DEMO_AGENT_URL=<an OpenAI-compatible API>` gives the demo host real DevCat Agent chats against that API (a local mock will do).

Requirements: Node 22 + pnpm, Rust, and the platform SDKs below. Run commands from `mobile/`.

### Android

Android Studio (SDK, NDK, Java 17), then:

```sh
rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android
pnpm tauri android init        # once; writes src-tauri/gen/android
scripts/android-setup.sh        # after each init: launcher icon, release build rules
pnpm tauri android dev         # on a connected phone or emulator
pnpm tauri android build --apk # release APK (sign it; see .github/workflows/mobile.yml)
```

**Updates keep the pairing.** Android updates an app only with an APK signed with the same key; with another key the old
app has to be uninstalled first, which deletes its pairings. So build and install with:

```sh
scripts/android-install.sh             # builds, signs and updates the app on the connected phone (USB or Wi-Fi)
scripts/android-install.sh --no-build  # the APK built before
```

It signs with one key, `~/.android/devcat-mobile.jks` (made the first time, its password in `devcat-mobile.pass` beside
it), and never uninstalls. Keep both files. For CI builds that update the same app, set the repository secrets
`ANDROID_KEYSTORE` (the `.jks` in base64), `ANDROID_KEYSTORE_PASSWORD` and `ANDROID_KEY_ALIAS` (`devcat`) to that key.

CI (`.github/workflows/mobile.yml`) builds an APK when it's run by hand from the Actions tab (releases don't build it for now; run it on a tag to attach the APK to that release). To install it: download `DevCat-Mobile.apk` (the workflow artifact, or the release asset) on the phone, open it, and allow "install unknown apps" for your browser once.

### iPhone

A Mac with a working Xcode, and an Apple ID (a free one installs on your own iPhone for 7 days; a paid Apple Developer account for longer and for TestFlight):

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
pnpm tauri ios init            # once; writes src-tauri/gen/apple
pnpm tauri ios dev --open      # opens Xcode: pick your team under Signing, run on the phone
```

`src-tauri/Info.ios.plist` adds the camera (QR code) and local network permission texts.

### Developing without a phone

The app also runs as a desktop window, and in a normal browser for UI work:

```sh
# a computer to talk to: real server and terminals, made-up databases / VPNs / clusters
(cd ../src-tauri && cargo run --example remotedemo)      # prints PAIR devcat://pair?…
# the phone side, as a desktop window
pnpm tauri dev
# or the phone side in a browser: the real Rust client behind a local HTTP bridge
(cd src-tauri && cargo run --example bridge)
pnpm mobile:bridge                                         # http://localhost:1442
```

`promo/mobile-capture.mjs` drives the browser version through every screen (used for screenshots). The demo host also serves the browser version: open the `WEB http://127.0.0.1:47199/#…` link it prints.

<img src="apps/apple/shared/Assets.xcassets/AppIcon.appiconset/mac-256.png" alt="" width="96" height="96">

# Yapper

Voice and text chat for a group of friends, running on a server you control.

![A Yapper community in the browser, with text channels, a group conversation, and friends in a voice channel](docs/assets/yapper-web.png)

Yapper is in private testing before its first release. Voice between real devices across the public internet has not completed acceptance yet. The [validation record](docs/validation.md) lists what was tested and what is still open.

## How it works

<img src="docs/assets/yapper-web-phone.png" alt="The same conversation in a phone browser" width="200" align="right">

**Friends join with a nickname.** You send an invitation, they pick a name and start talking. They need no account, email address, or password. You can also open the server to anyone who has its address.

**Every server is its own community.** There is no central Yapper account or service, and the app sends no automatic telemetry. Messages stay in your database, and voice passes through the LiveKit server in your installation.

**Text channels keep their history.** New members can read what was said before they joined. Unread marks follow you between devices, and nobody else sees what you have read. You decide whether old messages expire.

**Voice channels are always there to drop into.** Set the volume of each person, use push-to-talk, or deafen yourself. The microphone starts muted.

**You choose who helps run it.** Moderators can organize channels, remove messages, and mute, disconnect, or ban people.

The apps are in English and Polish. Connections are encrypted in transit but not end to end, so whoever runs the server can technically read its messages.

<br clear="right">

## Host your own server

You need a Linux server with a public IP address, a domain pointing to it, Docker with Compose 2.24.4 or newer, and the Node.js version from [`.node-version`](.node-version).

1. In a checkout of this repository, generate the passwords, keys, and one-time setup token:

   ```sh
   node scripts/setup-dev.ts
   ```

2. Add your domain and public IP address to the new `.env` file, and keep that file private:

   ```sh
   YAPPER_DOMAIN=chat.example.com
   YAPPER_PUBLIC_IP=203.0.113.10
   ```

3. Allow TCP ports 80, 443, and 7881 and UDP ports 443 and 7882 through the firewall, then start Yapper:

   ```sh
   docker compose --env-file .env up -d --build --wait
   ```

Open your domain in a browser and create the owner account with `SETUP_TOKEN` from `.env`. The token expires after 24 hours. Then sign in, create an invitation, and send it to your friends.

Before you rely on the server, read [Operations](docs/operations.md) for backups, updates, and voice on restrictive networks.

## Clients

Your server includes the Web client, so a browser is enough to join. The other clients are built from source.

| Client                                                           | Status                         |
| ---------------------------------------------------------------- | ------------------------------ |
| Web on desktop and mobile                                        | Planned for the first release  |
| [Windows and Linux](apps/desktop-gpui/README.md)                 | Planned for the first release  |
| [macOS](apps/apple/README.md) 26 or later on Apple Silicon       | Working, acceptance still open |
| [Android, iPhone, and iPad](apps/mobile/README.md)               | Working, acceptance still open |
| [Terminal](apps/terminal/README.md) on macOS, Linux, and Windows | Working, acceptance still open |

## Develop

Install the tool versions pinned in `.node-version`, `.bun-version`, `.go-version`, and `package.json`. Then, from the repository root:

```sh
pnpm install --frozen-lockfile
pnpm setup:dev
docker compose -f compose.dev.yaml up -d --wait
pnpm migrate:auth
pnpm migrate:server
pnpm dev
```

Open `http://127.0.0.1:5173` and create the owner with `SETUP_TOKEN` from `.env`. An existing `.env` is kept. The landing page runs on port 4321.

Run `pnpm check` before you submit a change. `pnpm test:integration` also needs the development databases and LiveKit, so run it only against a development installation. The [development workflow](docs/development.md) covers browser, Go, and Rust checks.

## Documentation

- [Product specification](docs/product.md): scope and user behavior
- [Architecture](docs/architecture.md) and [protocol contracts](docs/contracts.md): services, identity, events, and voice admission
- [Implementation plan](docs/implementation-plan.md) and [validation](docs/validation.md): progress, test records, and open checks
- [Development](docs/development.md) and [toolchain](docs/toolchain.md): repository layout, dependencies, and local checks
- [Operations](docs/operations.md): installation, updates, backup and restore, and diagnostics

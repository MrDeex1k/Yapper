# Installation and operations

The local Compose smoke installation has passed. A temporary Cloudflare Tunnel test also verified public HTTPS, login and chat over WSS. The tunnel was removed after testing. Stage 3 rehearsed backup, clean-project restore, update, and diagnostics locally. The desktop LAN call and local TURN fixture have separate evidence. Public-network media and deployment-host acceptance remain open. See the [Stage 3 record](evidence/stage-3-automated.md), [desktop call](evidence/stage-4-desktop.md), and [TURN test](development.md#turn-deployment-test). `compose.yaml` provides Caddy, Go, AUTH, PostgreSQL and LiveKit. Use `compose.smoke.yaml` only for loopback HTTP testing.

The base Compose configuration requires `YAPPER_DOMAIN` (trusted public domain), `YAPPER_PUBLIC_IP` (advertised media address), and the distinct secrets/database settings in `.env.example`. Ingress uses TCP 80/443; media uses TCP 7881 and UDP 7882. Internal signaling port 7880 must remain private so clients cannot bypass Go admission/revocation. The optional [TURN overlay](#turntls-on-one-public-ipv4-address) adds restrictive-network fallback. Generated development settings are not a production installation procedure.

## TURN/TLS on one public IPv4 address

`compose.turn.yaml` adds embedded LiveKit TURN/TLS. HAProxy routes the TURN hostname's TLS stream to LiveKit and other TLS streams to Caddy, sharing public TCP 443. TLS terminates at each service; HAProxy does not receive certificate private keys. This is an IPv4, single-host deployment option. Public network and real-device acceptance remain required before claiming reliable fallback.

Requirements:

- Docker Compose 2.24.4 or newer, including support for `!override`.
- Distinct `YAPPER_DOMAIN` and `YAPPER_TURN_DOMAIN` DNS names resolving directly to `YAPPER_PUBLIC_IP`. Do not put an HTTP-only CDN/proxy in front of the TURN hostname. TURN clients must send TLS SNI; encrypted ClientHello routing is not supported by this configuration.
- A trusted certificate chain and matching private key for the TURN hostname, in `fullchain.pem` and `privkey.pem` inside `YAPPER_TURN_CERT_DIR`. Use an absolute directory, restrict host access, and mount the directory read-only. Files under `deploy/certs/` are ignored by Git. Missing directories fail startup instead of being created implicitly.
- A nonoverlapping private subnet for HAProxy's TURN connection. Defaults are `YAPPER_TURN_PROXY_SUBNET=172.30.244.0/29` and `YAPPER_TURN_PROXY_IP=172.30.244.2`; change both consistently if they overlap host/VPN/Docker routes. Only that proxy address is trusted to supply PROXY headers to both Caddy and LiveKit on the private subnet. The router starts first to reserve its configured address. Signaling still uses the private application network and Go admission.

Start with the same protected environment file used by the base installation:

```sh
docker compose --env-file .env -f compose.yaml -f compose.turn.yaml up -d --build
```

Use both files on subsequent `up`, `restart`, `logs` and `down` commands. Do not combine the public overlay with `compose.smoke.yaml`. Keep database volumes when stopping an installation.

| Host port           | Purpose                                    |
| ------------------- | ------------------------------------------ |
| TCP 80              | Caddy HTTP/ACME                            |
| TCP 443             | HAProxy TLS passthrough for HTTPS and TURN |
| UDP 443             | Caddy HTTP/3                               |
| TCP 7881 / UDP 7882 | Direct LiveKit media                       |
| UDP 30000–30127     | TURN relay allocations                     |

Open these server firewall ports and preserve the port numbers through any host NAT. Clients using TURN/TLS need outbound TCP 443; the server still needs UDP connectivity for relayed traffic. The 128-port relay pool is an initial operational bound, not a capacity claim. The overlay allows four concurrent allocations per participant; revisit pool size, matching port mappings and the per-participant quota during measured capacity/reconnect testing. Private, loopback, link-local and multicast TURN peers retain LiveKit's default denial policy.

Caddy manages the application hostname's certificate as before. It also obtains and renews a certificate for the TURN hostname through the HTTP challenge on TCP 80. LiveKit reads PEM files only when it starts, so `turn-certificate` copies a newer certificate to `YAPPER_TURN_CERT_DIR` and restarts LiveKit. It does nothing while the installed certificate is valid for longer. A restart interrupts active voice connections.

```sh
node scripts/operations.ts turn-certificate --turn --project yapper --env-file .env
```

On a new installation LiveKit cannot start without the files. Create the empty directory, start `tls-router` and `ingress` with `docker compose … up -d --no-deps tls-router ingress`, wait for the certificate in the ingress log, run the command, and then start everything. The `yapper-turn-certificate` units in [`deploy/systemd`](../deploy/systemd) repeat the command every week. You can also supply your own certificate: replace both PEM files and restart LiveKit. Test renewed certificate validity and a relay connection before returning the server to service. Never disable client TLS validation to accommodate an invalid certificate.

See the [LiveKit 1.14.1 TURN listener and peer policy](https://github.com/livekit/livekit/blob/v1.14.1/pkg/service/turn.go), the [LiveKit 1.14.1 configuration](https://github.com/livekit/livekit/blob/v1.14.1/config-sample.yaml), and the [HAProxy 3.5 configuration](https://docs.haproxy.org/3.5/configuration.html).

## Guest IP blocks

The standard Compose stack configures Go to accept the client-address field set by Caddy on the private application network. Keep the Go HTTP listener unpublished. Caddy overwrites `X-Yapper-Client-IP` with its connection peer address. With the TURN overlay, HAProxy supplies the original TCP peer address to Caddy via PROXY v2. Direct Go runs use the socket peer. See the [Caddy PROXY protocol listener configuration](https://caddyserver.com/docs/caddyfile/options#proxy-protocol).

If an additional proxy or tunnel is placed in front of Caddy, the connection peer may represent multiple users. Verify address handling for that ingress path before using the IP block option. Go stores the last observed address of guest identities and addresses explicitly blocked by staff. An identity unban removes that identity's associated address blocks. Restrict database/backup access as for other membership data.

## Installation

Use a Linux host with Docker and Compose 2.24.4 or newer. Build for the host architecture with the repository's pinned Dockerfile. The full Stage 3 rehearsal used arm64 in OrbStack. Verify resource capacity on the actual deployment host before putting it into use.

1. Point a trusted domain at the host, set `YAPPER_DOMAIN` and `YAPPER_PUBLIC_IP` in a protected `.env`, and set the distinct credentials listed in [the environment template](../.env.example). `node scripts/setup-dev.ts` generates distinct random values and a setup token with a 24-hour expiry. Set the production domain and media IP before starting Compose. Keep `.env` readable only by the operator.
2. Allow TCP 80/443 and 7881 and UDP 443 and 7882. PostgreSQL 5432, AUTH 3001, Go 8080, and LiveKit signaling 7880 stay on the private Compose network. Use the TURN overlay above for additional ports and certificate requirements.
3. Run `docker compose --env-file .env up -d --build --wait`. PostgreSQL creates two separate databases and roles. Compose runs each service migration before starting its dependent service. Open the configured HTTPS origin and supply the one-time setup token locally. A configured installation rejects reuse of that token.
4. Check `GET /api/v1/health` through the trusted HTTPS origin. Sign in, join as a guest, send a message, and verify voice and any configured TURN path with a real client. Use the diagnostics command below to check dependent services.

Each container has a memory limit: 1 GiB for PostgreSQL and LiveKit, 512 MiB for Go and AUTH, and 256 MiB for the ingress. The [20-person rehearsal](evidence/stage-3-automated.md) peaked at about 330 MiB in all containers together. Set the `YAPPER_*_MEMORY` values from the environment template to raise a limit.

Set `YAPPER_AUTH_IMAGE`, `YAPPER_SERVER_IMAGE`, and `YAPPER_INGRESS_IMAGE` to release-specific references and retain the corresponding images or reproducible source. Record the installed source revision and all image IDs. The Web client is served by the same installation.

## Post-quantum transport

The base ingress prefers hybrid key exchange when the client supports it. Add `-f compose.pqc.yaml` after the base file to require TLS 1.3 with `X25519MLKEM768` on the application hostname. Keep the existing trusted public certificate and ACME renewal. This policy applies to HTTPS and application WebSockets. On the TURN overlay, the TURN listener and WebRTC media retain their own negotiation.

Add `-f compose.internal-tls.yaml` independently to secure Caddy → Go/AUTH, Go → AUTH/JWKS, Go → LiveKit signaling and Room Service, and both database connections. This also covers the database migration containers. The LiveKit TLS proxy shares its network namespace and forwards to LiveKit's loopback listener. A supervisor inside the LiveKit container restarts a crashed LiveKit process with bounded backoff, so the shared network namespace and the proxy stay in place. If the LiveKit container itself is restarted or recreated, the proxy detects the detached namespace and exits so Docker's restart policy reattaches it. Configure an absolute `YAPPER_INTERNAL_TLS_DIR` in the protected environment file. Provide the public CA certificate as `ca.crt` and a separate `tls.crt` and `tls.key` for each of the directories `auth`, `server`, `postgres`, and `livekit`. Each leaf needs a DNS subject alternative name matching its directory name. Keep the CA signing key offline. Protect each private key and grant read access only to its service. The pinned containers run AUTH as UID 1000, Go as UID 10001, PostgreSQL Alpine as UID 70, and the LiveKit TLS proxy as root. PostgreSQL accepts a key owned by its service account with mode `0600`, or a root-owned key readable by the service group with mode `0640`. Restart each affected service after a certificate replacement. Supply replacement internal service certificates before restoring to another host.

Validate one installation with each overlay before enforcing it on the public hostname. Record the negotiated TLS group for public HTTPS, WSS, and the protected internal legs. Check that a classical-only client and TLS 1.2 fail on the strict public profile. Verify that database connections reject plaintext and that service clients reject untrusted certificates. Keep Go, AUTH, PostgreSQL, and LiveKit signaling unexposed. Protect the live PostgreSQL volume with host-side encryption if offline disk confidentiality is required.

Use the same Compose files for startup, update, and diagnostics. Pass the corresponding `--pqc` and/or `--internal-tls` flags to the operator script. The internal overlay also works with loopback HTTP smoke testing. The public hybrid-only overlay requires HTTPS.

## Coordinated backup and restore

Run operator commands with Node 26 and the repository checked out. Supply the installed project's name and environment file when backing it up. Use the same profile flag for backup, verification, and restore. Choose `--turn` for an installation using the TURN overlay or `--smoke` for a disposable loopback drill.

```sh
node scripts/operations.ts backup --project yapper --env-file .env /protected/yapper-backup
node scripts/operations.ts verify /protected/yapper-backup
node scripts/operations.ts restore --project yapper-restore /protected/yapper-backup
```

Announce downtime first. The operator script takes deployment values from the selected environment file. Before stopping services, it compares the resolved values and image references with the installed containers and rejects mismatches without printing values. Finish any active migration and stop direct writers before the maintenance window. Run Compose updates and operator mutations serially from one operator account per project, and check for active commands before clearing a stale host operator lock.

Backup pauses the running application, AUTH, ingress and media services while both databases are dumped. Normally it resumes those services before computing archive checksums. With `--leave-stopped`, it keeps them stopped after writing a complete archive. On failure or interruption with SIGINT or SIGTERM, it attempts to resume the services it paused. Check `docker compose ps` after an interrupted maintenance operation. The protected archive includes both custom-format dumps, the environment, Compose files, image inventory, and a SHA-256 manifest. The AUTH dump and its original secret preserve signing and login material. The TURN profile includes its certificate and key. Caddy can reacquire managed HTTPS certificates on the restored host.

`--online` keeps every service running, so nobody loses a call or a connection. Each dump is consistent on its own, but the two databases are dumped one after another: the application first, AUTH second. An account created in between is therefore only unused after a restore. A password changed or an account removed in between has its later state. Anything sent after a dump started is not in the archive. Use the default, coordinated mode before an update or a move to another host. `--online` and `--leave-stopped` exclude each other.

Only accept an archive from protected operator storage. Checksums detect corruption. Keep backup copies off the host, restrict their access, and expire them under the installation's retention policy, including copies containing expired chat history. Keep the archive out of version control.

Restore validates the checksums and Compose configuration before provisioning a separate, empty project. On the destination, check out the source used for backup, retain the recorded images, and restore any TURN certificate files to the directory referenced in the archived environment. If import is interrupted, investigate and use a fresh destination project. The command leaves application services stopped until both databases are present. To resume on the clean destination, start the matching images using the archived environment and verify owner login, the prior guest identity, message history, roles, and voice admission.

Use a pinned `age` release with hybrid recipient support (1.3 or later) for off-host copies. Generate a hybrid identity on a protected recovery system with `age-keygen -pq` and transfer its public `age1pq1…` recipient to the backup host. A backup with `--recipient` writes only encrypted files to its destination. It uses a private staging directory alongside that destination, so use a protected local filesystem and upload the completed ciphertext directory after a successful exit. The staging directory can survive an abrupt host or process failure. Review and remove any abandoned staging directory before transferring files.

```sh
node scripts/operations.ts backup --project yapper --recipient "$BACKUP_RECIPIENT" /protected/backup.age
node scripts/operations.ts unseal-backup --identity /protected/recovery.agekey /protected/backup.age /protected/restored-backup
node scripts/operations.ts restore --project yapper-restore /protected/restored-backup
```

Pass the same overlay flags to backup, unseal, and restore. Unseal validates decrypted checksums before returning a directory usable by restore. Accept encrypted archives from authenticated operator storage and retain access to old identities until their backups expire. Keep decrypted recovery material on a protected filesystem and remove it after the recovered installation has been configured.

### Scheduled backups

`scheduled-backup` writes a new `<project>-<UTC timestamp>` archive to an existing directory and then removes its own oldest archives beyond `--keep` (default 14). It leaves other directories and incomplete archives alone. A failed run deletes its partial copy and keeps every older archive. All `backup` rules apply, including `--recipient` and the overlay flags. With `--online`, as in the provided unit, the services keep running. Without it, they stop while both databases are dumped.

```sh
node scripts/operations.ts scheduled-backup --online --project yapper --env-file .env --keep 14 /var/backups/yapper
```

The units in [`deploy/systemd`](../deploy/systemd) run this command every night at 04:00 host time and the [installation check](#installation-check) every five minutes. Adjust the user, paths, and overlay flags, and use one account for both units, because the operator lock belongs to an account. Copy the units to `/etc/systemd/system`, then run `systemctl enable --now yapper-backup.timer yapper-check.timer`. The backup directory must belong to that account with mode `0700`, and the account needs access to Docker. The archives stay on the same host, so copy them elsewhere as described above.

## Update and rollback

Run `update` from the checkout of the installed release. Fetch the new revision first and name it with `--to`. Use the same overlay flags as for a backup.

```sh
git fetch
node scripts/operations.ts update --project yapper --env-file .env --to <revision> /protected/before-update
```

The command does the following:

1. It checks that the checkout is clean, that the new revision contains the installed one, that the new release accepts the environment file, and that the PostgreSQL major version stays the same.
2. It names the running images `<project>-<service>:before-update-<revision>` and builds the new release in a temporary checkout. The application keeps running, and a failed build changes nothing for users.
3. It stops the application and writes a backup, as `backup --leave-stopped` does. The backup is the recovery point. `--recipient` encrypts it. If the backup fails, the application starts again.
4. It switches the checkout to the new revision, migrates both databases, starts the services, and checks them.

If step 4 fails, the application stays stopped and the command prints the backup, the previous revision, and the image names. Public traffic returns as soon as an update succeeds. To test a release before users reach it, block public access at the host firewall and keep it open for your own client. Then check sign-in, guest continuity, chat, and voice, and lift the block. Remove old `before-update` images when you no longer need them.

To go back after a failed update:

1. Run `git checkout --detach <previous revision>`. Tag each `before-update` image with the name that Compose uses for that service, for example `yapper-server:0.1.0-dev`.
2. Run `docker compose up -d --no-build --wait` with the original arguments. Each server migration run is one transaction, so a failed migration leaves the previous schema in place and the previous release starts.
3. If the server reports `database schema is newer than this release`, restore the backup instead. Before restoring a TURN project on the same host, run `docker compose down` for the failed project and keep its named volumes. This releases the fixed TURN subnet. The restored state omits writes made after the backup.

A major PostgreSQL version change requires restoring logical dumps into a compatible fresh version. Never point a newer major version at an older version's data directory.

## Owner recovery and signing keys

On the host, stop ingress, Go, AUTH, and LiveKit, leaving PostgreSQL available. Back up the installation first. Supply the replacement password in a private file on stdin, run the host-only command, and remove the temporary file when finished.

```sh
node scripts/operations.ts recover-owner --project yapper --env-file .env < /protected/new-password
docker compose --env-file .env up -d --wait
```

The command changes the bootstrapped owner's credential for the existing account, deletes its existing sessions in the same transaction, and records an operator audit event with the revoked session count. The community API, event streams and voice grants enforce active sessions. The signature-check endpoint `/api/v1/identity` can still identify a signed token until expiry and grants no community privileges. The maintenance stops disconnect existing calls and prevent new sign-ins during the change.

Use this command when the owner's password is lost. An owner who knows the current password can change it in any client.

AUTH allows 10 sign-in attempts for one account from one address and 100 for one account from all addresses in 15 minutes. After that, sign-in returns 429 until the period passes.

Signing keys rotate lazily on token issuance after a 30-day lifetime. AUTH publishes retired public keys for a further 10 minutes, covering the maximum five-minute JWT lifetime and normal verifier refresh. AUTH queries only keys still within their lifetime or grace period. Concurrent issuance shares one live key per signing algorithm. Migration assigns an expiry to existing keys without one. Preserve the AUTH secret and database together across restore. Test the overlap and retirement against both AUTH and Go. Go refreshes its JWKS on a new key and rate-limits refresh attempts to protect AUTH.

## Diagnostics and request limits

Run `node scripts/operations.ts diagnostics --project yapper --env-file .env` on the host. A temporary probe uses the installed AUTH image on the private network and queries Go, AUTH and LiveKit independently. The structured output contains Compose service state and image references, application database readiness, AUTH readiness, LiveKit reachability, active event streams, unrevoked voice grants, database size and pool use, and the number, failures and total duration of requests since the application started. `requestMs / requests` gives the average duration. Save the output privately and review it before sharing. The export omits raw logs and credentials.

### Installation check

`check` prints one line for each problem and exits with status 1 when it finds any. Add the scheduled backup directory to check its newest archive as well.

```sh
node scripts/operations.ts check --project yapper --env-file .env /var/backups/yapper
```

It reports a stopped or unhealthy service, an application that cannot reach its database, AUTH, or LiveKit, a public, TURN, or internal certificate that expires within 14 days, less than 2 GiB of free disk space or less than both 10% and 20 GiB, and a newest backup older than `--max-backup-age` hours (default 26). Service, readiness, and certificate checks are skipped while another operator command holds the lock, and the output says so instead of reporting that all checks passed. A lock older than one hour is reported.

Set `YAPPER_ALERT_URL` in the process environment to receive a plain-text `POST` when the set of problems changes, once a day while it stays the same, and once when all checks pass again. A problem found before maintenance stays open until its check runs again, so a skipped check never counts as passed. The state file is kept in `STATE_DIRECTORY` or the temporary directory. The message names the project and the problems and carries no credentials. This check runs on the same host and cannot report that the host itself is down, so add an external probe of `GET /api/v1/health` if that matters.

Containers report their own health to Compose. A dependency outage leaves the Go container healthy, because restarting it would not help, and appears in `check` and `diagnostics` instead.

After origin and ingress-address validation, Go includes a generated `X-Request-ID` on application responses and records the matching ID, route template and status for rejected API POST requests, including media grants and guest admission. Inspect local logs using `docker compose logs --tail 100 server`. The Compose local log driver keeps three files of up to 10 MB per service before compression. Diagnostic HTTP endpoints are private. A `request failed` entry records each 503 response with its route, duration, and cause. Go also logs each database statement that takes 500 ms or longer, without its arguments. A grant count measures authenticated approvals and can include a client that has yet to establish media.

Set `YAPPER_GUEST_JOINS_PER_MINUTE` (default 180, by verified client IP) and `YAPPER_MESSAGES_PER_MINUTE` (default 120, by participant). Zero disables the corresponding limit. Both limits are kept in process and refill continuously instead of resetting each minute. A participant can send a burst of up to 20 messages; an address can admit up to its full minute allowance at once. A rejected request returns HTTP 429 and `Retry-After`. A shared IP shares its admission budget, so size the limit for the expected network. Keep Go unpublished and the trusted-ingress address configuration in place. Guests' existing messages and request ID deduplication are preserved across retries.

Go removes a voice session that has had no signaling connection for five minutes. The participant can then join again as usual.

## Client distribution

The first private release baseline covers GPUI on Windows and Linux and Web on supported browsers, including macOS. The desktop verification record covers local builds and a Windows LAN call. Clean install and update coverage, signing status, and supported distributions belong in the release checklist. Native mobile and macOS have separate build instructions and distribution gates. See [Validation](validation.md#first-private-release-checklist).

Before public distribution, revisit installer signing/notarization, update trust, artifact integrity, supported architectures, and license selection. License selection is deferred because the current scope is private testing; do not invent a license or describe the project as open source without one.

## Repository history reset

**Approved intent:** keep `MrDeex1k/Yapper` on GitHub and start a completely new Git history. **Current status:** reset executed on 2026-09-29; see [evidence and remaining limitations](evidence/stage-0.md#repository-reset).

Execute this as a dedicated operation at the start of implementation, not as an incidental documentation edit:

1. Inspect the remote's current default branch, branch/tag refs, protections, active PRs, and any attached worktrees. Preserve the new approved documents. Record the intended ref changes before applying them.
2. Initialize a fresh local repository with a root commit containing the new baseline; ensure it has no parent from the old history. Keep credentials, generated output, and backups out of that commit.
3. Replace the remote default branch with the new root using an explicit expected-old-ref guard. If the remote changed since inspection, inspect again rather than overwriting unexpected work.
4. Remove obsolete project-owned branch and tag refs retaining the old history according to the recorded reset scope. Identify any PR or protected-ref blocker instead of assuming the default-branch rewrite removes every reference.
5. Verify a fresh clone has the intended new root and only the intended branches/tags, and that repository identity/settings remain intact. Restore any temporarily adjusted protection and apply the squash-only workflow.

Repository deletion is excluded. Git history replacement does not guarantee physical erasure from GitHub retention, PR refs, forks, cached objects, or other people's clones. Releases, build artifacts, and packages are separate resources; inspect and address their scope explicitly during the reset instead of assuming a force-push removes them.

The procedure above is retained for audit; the linked evidence records what was actually executed.

## Database connection credentials

Compose passes `AUTH_DB_PASSWORD` and `APP_DB_PASSWORD` as separate `AUTH_DATABASE_PASSWORD` and `DATABASE_PASSWORD` service environment values. Do not URI-encode those raw password variables manually. AUTH encodes its URL password component and Go supplies the pgx password field; reserved URL characters remain password data. When setting Compose environment files, quote literal dollar signs according to Compose environment-file syntax. Local development URLs remain supported when the separate password override is absent.

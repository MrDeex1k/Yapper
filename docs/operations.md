# Installation and operations

`compose.yaml` provides Caddy, Go, AUTH, PostgreSQL, LiveKit, and RustFS. Use `compose.smoke.yaml` only for loopback HTTP testing. Backup, restore, update, and diagnostics were rehearsed locally; media over a public network and acceptance on a deployment host remain open. See the [Stage 3 record](evidence/stage-3-automated.md).

The base Compose configuration requires `YAPPER_DOMAIN` (trusted public domain), `YAPPER_PUBLIC_IP` (advertised media address), and the distinct secrets/database settings in `.env.example`. Ingress uses TCP 80/443; media uses TCP 7881 and UDP 7882. Internal signaling port 7880 must remain private so clients cannot bypass Go admission/revocation. The optional [TURN overlay](#turntls-on-one-public-ipv4-address) adds restrictive-network fallback. Generated development settings are not a production installation procedure.

## TURN/TLS on one public IPv4 address

`compose.turn.yaml` adds embedded LiveKit TURN/TLS. HAProxy routes the TURN hostname's TLS stream to LiveKit and other TLS streams to Caddy, sharing public TCP 443. TLS terminates at each service; HAProxy does not receive certificate private keys. This is an IPv4, single-host deployment option. Public network and real-device acceptance remain required before claiming reliable fallback.

Requirements:

- Docker Compose 2.24.4 or newer, including support for `!override`.
- Distinct `YAPPER_DOMAIN` and `YAPPER_TURN_DOMAIN` DNS names resolving directly to `YAPPER_PUBLIC_IP`. Do not put an HTTP-only CDN/proxy in front of the TURN hostname. TURN clients must send TLS SNI; encrypted ClientHello routing is not supported by this configuration.
- A trusted certificate chain and matching private key for the TURN hostname, in `fullchain.pem` and `privkey.pem` inside `YAPPER_TURN_CERT_DIR`. Use an absolute directory, restrict host access, and mount the directory read-only. Files under `deploy/certs/` are ignored by Git. Missing directories fail startup instead of being created implicitly.
- Set `YAPPER_TURN_UID` (default 10002) to the nonzero UID of the account running `turn-certificate` on Linux. For the sample systemd unit, use the result of `id -u yapper`. That account must own the certificate directory, the hidden rotation directories and the files inside them. Use mode `0700` for directories and `0600` for keys. LiveKit reads the files under this UID. Account for UID mapping if the engine remaps users.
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

Caddy manages the application hostname's certificate as before. It also obtains and renews a certificate for the TURN hostname through the HTTP challenge on TCP 80. LiveKit reads PEM files only when it starts, so `turn-certificate` copies a newer certificate to `YAPPER_TURN_CERT_DIR` and restarts LiveKit. It keeps a valid matching pair with a later expiry. Both file names follow a shared relative symlink inside the mount so renewal can switch the pair together. Preserve these links and their hidden target directory when moving the installation, or copy both PEM files by following the links. A restart interrupts active voice connections.

When LiveKit is running, the command compares the certificate served on local TCP 443 using TURN SNI with the installed certificate. A pending restart is recorded in `.restart-required` until the served fingerprint matches. Rerun the command after a failed restart. If LiveKit stopped, start it first. On initial installation the command only installs the files until LiveKit starts.

```sh
node scripts/operations.ts turn-certificate --turn --project yapper --env-file .env
```

On a new installation LiveKit cannot start without the files. Create the empty directory, start `tls-router` and `ingress` with `docker compose … up -d --no-deps tls-router ingress`, wait for the certificate in the ingress log, run the command, and then start everything. The `yapper-turn-certificate` units in [`deploy/systemd`](../deploy/systemd) repeat the command every week. You can also supply your own certificate: replace both PEM files and restart LiveKit. Test renewed certificate validity and a relay connection before returning the server to service. Never disable client TLS validation to accommodate an invalid certificate.

See the [LiveKit 1.14.1 TURN listener and peer policy](https://github.com/livekit/livekit/blob/v1.14.1/pkg/service/turn.go), the [LiveKit 1.14.1 configuration](https://github.com/livekit/livekit/blob/v1.14.1/config-sample.yaml), and the [HAProxy 3.5 configuration](https://docs.haproxy.org/3.5/configuration.html).

## Guest IP blocks

The standard Compose stack configures Go to accept the client-address field set by Caddy on the private application network. Keep the Go HTTP listener unpublished. Caddy overwrites `X-Yapper-Client-IP` with its connection peer address. With the TURN overlay, HAProxy supplies the original TCP peer address to Caddy via PROXY v2. Direct Go runs use the socket peer. See the [Caddy PROXY protocol listener configuration](https://caddyserver.com/docs/caddyfile/options#proxy-protocol).

If an additional proxy or tunnel is placed in front of Caddy, the connection peer may represent multiple users. Verify address handling for that ingress path before using the IP block option. Go stores the last observed address of guest identities and addresses explicitly blocked by staff. An identity unban removes that identity's associated address blocks. Restrict database/backup access as for other membership data.

## Installation

Use a Linux host with Docker and Compose 2.24.4 or newer. Start with empty project volumes. Build for the host architecture using the pinned [Dockerfile](../Dockerfile), [base Compose file](../compose.yaml) and selected overlays. Compose initializes the data directories with the service accounts on first start. The full Stage 3 rehearsal used arm64 in OrbStack. Verify resource capacity on the actual deployment host before putting it into use.

1. Point a trusted domain at the host, set `YAPPER_DOMAIN` and `YAPPER_PUBLIC_IP` in a protected `.env`, and set the distinct credentials listed in [the environment template](../.env.example). `node scripts/setup-dev.ts` generates distinct random values and a setup token with a 24-hour expiry. Set the production domain and media IP before starting Compose. Keep `.env` readable only by the operator.
2. Allow TCP 80/443 and 7881 and UDP 443 and 7882. PostgreSQL 5432, AUTH 3001, Go 8080, and LiveKit signaling 7880 stay on the private Compose network. Use the TURN overlay above for additional ports and certificate requirements.
3. Run `docker compose --env-file .env up -d --build --wait`. PostgreSQL creates two separate databases and roles. Compose runs each service migration before starting its dependent service. Open the configured HTTPS origin and supply the one-time setup token locally. A configured installation rejects reuse of that token.
4. Check `GET /api/v1/health` through the trusted HTTPS origin. Sign in, join as a guest, send a message, and verify voice and any configured TURN path with a real client. Use the diagnostics command below to check dependent services.

The default memory limits are 1 GiB each for PostgreSQL and LiveKit, 512 MiB each for Go, AUTH, their migration jobs and RustFS, 256 MiB for ingress and 128 MiB each for the optional TLS proxies. The [20-person rehearsal](evidence/stage-3-automated.md), which predates RustFS, peaked at about 330 MiB in all containers together. The environment template lists the adjustable limits.

Set `YAPPER_AUTH_IMAGE`, `YAPPER_SERVER_IMAGE`, and `YAPPER_INGRESS_IMAGE` to release-specific references and retain the corresponding images or reproducible source. Record the installed source revision and all image IDs. The Web client is served by the same installation.

### Container permissions

The multi-stage Dockerfile builds the Web client, AUTH dependencies and Go binary as unprivileged users. The final images contain the deployed files, with no build workspace. Compose runs every service and migration job with a nonzero UID and GID, a read-only root filesystem, all Linux capabilities dropped and `no-new-privileges`. The ingress and TURN listeners use a per-network-namespace unprivileged port threshold. Host ports and the host's own threshold stay unchanged.

PostgreSQL (70), RustFS (10001) and ingress (10003) write to their named volumes. Temporary mounts hold the PostgreSQL socket and scratch files, RustFS scratch files and the LiveKit TLS proxy's disposable Caddy state. RustFS sends logs to Docker. AUTH (1000), Go (10001), LiveKit (10002 by default) and HAProxy (99) require no writable application directories. Keep bind-mounted configuration readable by the corresponding UID.

To restart the entire installation, use `docker compose stop` followed by `docker compose up -d --no-build --wait` with the original project and overlay arguments. A blanket `restart` can start completed migration jobs before PostgreSQL is ready. Protect access to Docker and the environment file. Docker administrators can still inspect container credentials.

### Attachment storage

RustFS keeps the files of messages in the `rustfs-data` volume. It has no published port. Only Go talks to it, with `S3_ACCESS_KEY` and `S3_SECRET_KEY` from the environment file. The owner sets the space for files in the server settings. The default is 5 GB, and 0 turns uploads off. Leave room for that amount on the Docker disk, and again wherever backups are kept. Chat and voice keep working while the file store is down.

To use Amazon S3 or a similar service instead of RustFS, add `-f compose.external-s3.yaml` as the last file and pass `--external-s3` to every operator command. Set these values:

| Variable                         | Value                                                                                  |
| -------------------------------- | -------------------------------------------------------------------------------------- |
| `YAPPER_S3_ENDPOINT`             | HTTPS origin of the service, for example `https://s3.eu-central-1.amazonaws.com`       |
| `YAPPER_S3_REGION`               | Region of the bucket                                                                   |
| `YAPPER_S3_BUCKET`               | A private bucket for this installation only. Go creates it when the key pair allows it |
| `S3_ACCESS_KEY`, `S3_SECRET_KEY` | A key pair that can list the bucket and read, write, and delete its objects            |

Choose the store before people send files. The operator script does not move files between stores.

## Post-quantum transport

The base ingress prefers hybrid key exchange when the client supports it. Add `-f compose.pqc.yaml` after the base file to require TLS 1.3 with `X25519MLKEM768` on the application hostname. Keep the existing trusted public certificate and ACME renewal. This policy applies to HTTPS and application WebSockets. On the TURN overlay, the TURN listener and WebRTC media retain their own negotiation.

Add `-f compose.internal-tls.yaml` independently to protect the internal connections: Caddy to Go and AUTH, Go to AUTH, LiveKit, and RustFS, and all database connections, including migrations.

1. Set an absolute `YAPPER_INTERNAL_TLS_DIR` in the protected environment file.
2. Put the public CA certificate there as `ca.crt`. Keep the CA signing key offline.
3. Add `tls.crt` and `tls.key` in each of the directories `auth`, `server`, `postgres`, and `livekit`. Each certificate needs a DNS subject alternative name that matches its directory name.
4. Add `rustfs/rustfs_cert.pem`, `rustfs/rustfs_key.pem`, and a copy of the CA certificate as `rustfs/ca.crt`, unless an external S3 service holds the files. The certificate needs the name `rustfs`, and UID 10001 must be able to read the three files.
5. Let only its own service read each key. AUTH runs as UID 1000, Go as UID 10001, PostgreSQL as UID 70, and the LiveKit TLS proxy as UID 10004. PostgreSQL accepts a key that it owns with mode `0600`, or a root-owned key readable by its group with mode `0640`.

Go prefers the hybrid group for RustFS, but RustFS 1.1.0 has no setting that refuses classical groups or TLS 1.2. The other internal services accept only the hybrid group.

Restart each affected service after replacing its certificate, and supply new internal certificates before restoring to another host. The LiveKit TLS proxy shares LiveKit's network namespace. A crashed LiveKit process restarts inside its container, and after a restart of the whole container the proxy exits so that Docker attaches it again.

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

Backup pauses the running application, AUTH, ingress and media services while both databases are dumped and new attachments are copied. Normally it resumes those services before computing archive checksums. With `--leave-stopped`, it keeps them stopped after writing a complete archive. On failure or interruption with SIGINT or SIGTERM, it attempts to resume the services it paused. Check `docker compose ps` after an interrupted maintenance operation. The protected archive includes both custom-format dumps, the environment, Compose files, image inventory, and a SHA-256 manifest. The AUTH dump and its original secret preserve signing and login material. The TURN profile includes its certificate and key. Caddy can reacquire managed HTTPS certificates on the restored host.

`--online` keeps every service running, so nobody loses a call or a connection. Each dump is consistent on its own, but the two databases are dumped one after another: the application first, AUTH second. An account created in between is therefore only unused after a restore. A password changed or an account removed in between has its later state. Anything sent after a dump started is not in the archive. Use the default, coordinated mode before an update or a move to another host. `--online` and `--leave-stopped` exclude each other.

Only accept an archive from protected operator storage. Checksums detect corruption. Keep backup copies off the host, restrict their access, and expire them under the installation's retention policy, including copies containing expired chat history. Keep the archive out of version control.

Restore validates the checksums and Compose configuration before provisioning a separate, empty project. On the destination, check out the source used for backup, retain the recorded images, and restore any TURN certificate files to the directory referenced in the archived environment. If import is interrupted, investigate and use a fresh destination project. The command leaves application services stopped until both databases are present. To resume on the clean destination, start the matching images using the archived environment and verify owner login, the prior guest identity, message history, an attachment, roles, and voice admission.

Use a pinned `age` release with hybrid recipient support (1.3 or later) for off-host copies. Generate a hybrid identity on a protected recovery system with `age-keygen -pq` and transfer its public `age1pq1…` recipient to the backup host. A backup with `--recipient` writes only encrypted files to its destination. It uses a private staging directory alongside that destination, so use a protected local filesystem and upload the completed ciphertext directory after a successful exit. The staging directory can survive an abrupt host or process failure. Review and remove any abandoned staging directory before transferring files.

```sh
node scripts/operations.ts backup --project yapper --recipient "$BACKUP_RECIPIENT" /protected/backup.age
node scripts/operations.ts unseal-backup --identity /protected/recovery.agekey /protected/backup.age /protected/restored-backup
node scripts/operations.ts restore --project yapper-restore /protected/restored-backup
```

Pass the same overlay flags to backup, unseal, and restore. Unseal validates decrypted checksums before returning a directory usable by restore. Accept encrypted archives from authenticated operator storage and retain access to old identities until their backups expire. Keep decrypted recovery material on a protected filesystem and remove it after the recovered installation has been configured.

### Attachments in a backup

A backup copies files through the S3 API, so it works the same with RustFS and an external service. The application dump and `attachments.json` use the same PostgreSQL snapshot. The list records each file with its size and SHA-256 digest, and the files are in `attachments/`.

- A file that the newest backup of the project in the same parent directory already has becomes a hard link. It takes disk space once, and deleting one backup does not affect the others. Use a tool that preserves hard links to copy several backups at once, such as `rsync -H`. Otherwise each copy is complete and takes its full size.
- An encrypted backup always holds every file, in `attachments.tar.age`. Plaintext files are not written to the staging directory.
- A file that is deleted while an online backup runs can be missing from the copy. The backup records each missing object with a `.missing` entry and names the first 20. A coordinated backup, including the one before an update, fails on a missing object unless you [accept the gap](#missing-attachments). Restore reports imported and missing counts and fails if a required object has no entry. After an online restore, messages show recorded gaps as unavailable.
- A stored file that no longer matches its digest ends the backup with an error that names the attachment. The older backups stay in place. Restore that object from one of them, or delete its message.

Restore copies the files after the databases and accepts only an empty bucket, because two installations must never share one. An external bucket usually still holds the files of the old installation, so name a new one:

```sh
node scripts/operations.ts restore --external-s3 --bucket yapper-restored --project yapper-restore /protected/yapper-backup
```

Then set `YAPPER_S3_BUCKET` to the same name in the archived environment file before you start the services.

### Missing attachments

The database can refer to a file that the file store no longer has, for example after the restore of an online backup with recorded gaps. Online backups keep working. A coordinated backup and `update` stop, name the missing files, and start the application again. Choose one way to continue:

- Restore the object. Copy the file with that identifier from `attachments/` in an older backup to the key `attachments/<identifier>` in the bucket.
- Delete the message that holds the file. This query finds it:

  ```sh
  docker compose --env-file .env exec postgres psql -U postgres yapper_app -c "SELECT c.name AS channel, p.nickname AS author, m.created_at, a.name AS file FROM attachments a JOIN messages m ON m.id=a.message_id JOIN channels c ON c.id=m.channel_id JOIN participants p ON p.id=m.author_id WHERE a.id='<identifier>'"
  ```

  No row means that the file was uploaded but not sent. The server removes such a file after 24 hours.

- Accept the gaps. Repeat the command with a new backup directory and `--allow-missing`:

  ```sh
  node scripts/operations.ts update --allow-missing --project yapper --env-file .env --to <revision> /protected/before-update
  ```

  The backup records every gap, and `verify` and `restore` accept it. The flag accepts all missing files, not only the ones from an earlier error, so compare the names that it prints. It also works with `backup` and with `scheduled-backup` without `--online`. Do not add it to a schedule, because it would hide a new loss.

### Scheduled backups

`scheduled-backup` writes a new `<project>-<UTC timestamp>` archive to an existing directory and then removes its own oldest archives beyond `--keep` (default 14). It leaves other directories and incomplete archives alone. A failed run deletes its partial copy and keeps every older archive. All `backup` rules apply, including `--recipient` and the overlay flags. With `--online`, as in the provided unit, the services keep running. Without it, they stop while both databases are dumped and new attachments are copied.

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

If step 4 fails, the command tries to stop the application and checks the running services. If it cannot confirm the stop, isolate traffic and verify that the services have stopped before restoring. The command prints the backup, the previous revision, and the image names. Public traffic returns as soon as an update succeeds. To test a release before users reach it, block public access at the host firewall and keep it open for your own client. Then check sign-in, guest continuity, chat, and voice, and lift the block. Remove old `before-update` images when you no longer need them.

To go back after a failed update:

1. Run `git checkout --detach <previous revision>`. Tag each `before-update` image with the name that Compose uses for that service, for example `yapper-server:0.1.0-dev`.
2. Run `docker compose up -d --no-build --wait` with the original arguments. Each server migration run is one transaction, so a failed migration leaves the previous schema in place and the previous release starts.
3. If the server reports `database schema is newer than this release`, restore the backup instead. Before restoring a TURN project on the same host, run `docker compose down` for the failed project and keep its named volumes. This releases the fixed TURN subnet. The restored state omits writes made after the backup.

The release with message search installs the `pg_trgm` extension and builds two indexes while it migrates. The bundled PostgreSQL image contains the extension, and the application role installs it without superuser rights. Building the indexes took less than a second for 200,000 messages on a developer machine. A larger history takes longer, and the application is stopped during that time.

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

Run `node scripts/operations.ts diagnostics --project yapper --env-file .env` on the host. A temporary probe uses the installed AUTH image on the private network and queries Go, AUTH and LiveKit independently. The structured output contains Compose service state and image references, application database readiness, AUTH readiness, LiveKit and file store reachability, active event streams, unrevoked voice grants, database size and pool use, and the number, failures and total duration of requests since the application started. `requestMs / requests` gives the average duration. Save the output privately and review it before sharing. The export omits raw logs and credentials.

### Installation check

`check` prints one line for each problem and exits with status 1 when it finds any. Add the scheduled backup directory to check its newest archive as well.

```sh
node scripts/operations.ts check --project yapper --env-file .env /var/backups/yapper
```

It reports a stopped or unhealthy service, an application that cannot reach its database, AUTH, LiveKit, or the file store, a public, TURN, or internal certificate that expires within 14 days, less than 2 GiB of free disk space or less than both 10% and 20 GiB, and a newest backup older than `--max-backup-age` hours (default 26). Service, storage, readiness, and certificate checks are skipped while another operator command holds the lock, and the output says so instead of reporting that all checks passed. A lock older than one hour is reported.

Set `YAPPER_ALERT_URL` in the process environment to receive a plain-text `POST` when the set of problems changes, once a day while it stays the same, and once when all checks pass again. A problem found before maintenance stays open until its check runs again, so a skipped check never counts as passed. The state file is kept in `STATE_DIRECTORY` or the temporary directory. The message names the project and the problems and carries no credentials. This check runs on the same host and cannot report that the host itself is down, so add an external probe of `GET /api/v1/health` if that matters.

Containers report their own health to Compose. A dependency outage leaves the Go container healthy, because restarting it would not help, and appears in `check` and `diagnostics` instead.

After origin and ingress-address validation, Go includes a generated `X-Request-ID` on application responses and records the matching ID, route template and status for rejected API POST requests, including media grants and guest admission. Inspect local logs using `docker compose logs --tail 100 server`. The Compose local log driver keeps three files of up to 10 MB per service before compression. Diagnostic HTTP endpoints are private. A `request failed` entry records each 503 response with its route, duration, and cause. Go also logs each database statement that takes 500 ms or longer, without its arguments. A grant count measures authenticated approvals and can include a client that has yet to establish media.

Set `YAPPER_GUEST_JOINS_PER_MINUTE` (default 180, by verified client IP) and `YAPPER_MESSAGES_PER_MINUTE` (default 120, by participant). Zero disables the corresponding limit. Both limits are kept in process and refill continuously instead of resetting each minute. A participant can send a burst of up to 20 messages; an address can admit up to its full minute allowance at once. A rejected request returns HTTP 429 and `Retry-After`. A shared IP shares its admission budget, so size the limit for the expected network. Keep Go unpublished and the trusted-ingress address configuration in place. Guests' existing messages and request ID deduplication are preserved across retries.

Go removes a voice session that has had no signaling connection for five minutes. The participant can then join again as usual.

## Client distribution

The first private release baseline covers GPUI on Windows and Linux and Web on supported browsers, including macOS. The desktop verification record covers local builds and a Windows LAN call. Clean install and update coverage, signing status, and supported distributions belong in the release checklist. Native mobile and macOS have separate build instructions and distribution gates. See [Validation](validation.md#first-private-release-checklist).

Before public distribution, revisit installer signing/notarization, update trust, artifact integrity, supported architectures, and license selection. License selection is deferred because the current scope is private testing; do not invent a license or describe the project as open source without one.

## Repository history reset

The history was replaced once, on 2026-09-29. The [record](evidence/stage-0.md#repository-reset) holds the procedure and what it did not erase. Do it again only as a separate operation that the owner approves, and keep the GitHub repository.

## Database connection credentials

Compose passes `AUTH_DB_PASSWORD` and `APP_DB_PASSWORD` as separate `AUTH_DATABASE_PASSWORD` and `DATABASE_PASSWORD` service environment values. Do not URI-encode those raw password variables manually. AUTH encodes its URL password component and Go supplies the pgx password field; reserved URL characters remain password data. When setting Compose environment files, quote literal dollar signs according to Compose environment-file syntax. Local development URLs remain supported when the separate password override is absent.

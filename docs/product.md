# Product specification

## Purpose and constraints

The first product is a private, self-hosted communicator for friends with dependable voice and basic text chat. Discord-like capabilities are the long-term direction, not a requirement to duplicate Discord in the first release.

Development is performed by one person with a few hours available per week. Work is sequenced by dependencies and completion gates rather than calendar estimates. The developer is familiar with the selected technologies.

One Docker Compose project represents one independent server/community. Operators initially use a Linux VPS or another server with a public address, a domain, HTTPS, and Docker Compose. Hosting behind a home router is a later deployment scenario.

The initial acceptance workload is 100 stored participant identities/accounts, 30 simultaneously online participants, and 20 simultaneous voice participants, with at most 10 in each voice channel during the test. These are test targets, not hard-coded product caps. Capacity claims must name the tested hardware, network, and workload. Hardware-only scalability is an aspiration; bandwidth, software behavior, and deployment topology also require measurement.

## Joining and identity

- The browser client is served by the community's own installation and already knows its server address.
- The desktop client accepts a domain or IP address with an optional port. Public installations require trusted HTTPS, including valid certificates for the address users enter.
- A participant enters a nickname without creating an account or password. The client receives a persistent identity scoped to this installation.
- Nicknames are changeable display labels, not identity proofs. Messages and permissions reference immutable server-side identifiers.
- Losing client data creates a new guest identity. Reusing the same nickname does not restore message ownership or permissions. The application explains this limitation.
- Identity transfer, guest recovery, and linking a guest to a registered account are later features. Store identity references so those features can be added without rewriting message authorship.
- Each server defaults to invitation-only admission. The owner can enable open admission, allowing anyone with the address to join.
- The server removes a guest identity after 400 days without a visit, which is longer than its cookie lasts, unless that guest wrote a message, reacted to one that still exists, voted in a poll that still exists, is banned, or appears in the audit log. It removes an ended invitation after 30 days.
- Invitations are links/codes with optional expiration, usage limits, and revocation. Existing membership and invitation validity are separate concepts: revoking an invitation stops new admission; removing an existing participant requires moderation.

## Roles and administration

The first release has three fixed roles:

| Role        | Capabilities                                                                                                        |
| ----------- | ------------------------------------------------------------------------------------------------------------------- |
| Owner       | Installation configuration, channel/category management, invitations, moderator assignment, and moderation          |
| Moderator   | Organize and archive channels, disconnect from voice or the server, ban, force microphone mute, and delete messages |
| Participant | Read accessible history, send/edit/delete own messages, and join permitted voice channels                           |

Owners and moderators use local Better Auth accounts. Guests do not acquire privileged roles solely through a nickname or a browser preference. Moderation actions are available in the client. Installation management is available in its administration area. The owner can search eligible registered accounts to assign or revoke the moderator role. Removing someone from voice preserves their text session and allows a manual rejoin.

Owners and moderators can archive text and voice channels. Permanent deletion is reserved for owners. Archiving keeps text history readable, stops new messages and ends active voice sessions. Permanent deletion hides the channel and its messages at once, then removes the stored messages from the live installation in the background. Older backups retain their original data until they expire under the installation's backup policy.

Owners can initiate permanent deletion in Web, Android, iOS/iPadOS, macOS, Windows/Linux GPUI, and the terminal. The [validation record](evidence/contextual-server-management.md) tracks platform acceptance of these controls.

A one-time setup token obtained on the host authorizes creation of the first owner. The initial login uses a username and password without mandatory SMTP. Owners and moderators can change their own password or sign out everywhere in every client. Recovery of a lost owner password is a host-side operation. Custom roles and per-channel permission matrices are deferred.

Bans target persistent identities. Optional IP blocking and admission/message rate limits supplement them. An anonymous participant on an open server may evade an identity ban by clearing client data; IP blocking can affect unrelated users sharing an address. Operators can switch to invitations when needed. Permanent identification of anonymous people is not promised.

## Text communication

- Categories and text channels, shared persistent history, and paginated history retrieval.
- Admitted participants can read history from before they joined.
- Clients mark a text channel that received messages from other people since it was last open. The server keeps the position, so the marks survive a restart of the client and cover messages sent while it was closed. Reading a channel on one device clears its mark on the others. Nobody else sees who read what.
- Web addresses that start with `http://` or `https://` are links. They open in the default browser.
- Participants can edit and delete their own messages; moderators and the owner can delete messages.
- Retention is installation-wide: no automatic expiry by default, with an optional maximum age in days.
- Technical default: message deletion removes the visible message body while preserving only minimal identifiers needed for references and moderation. Document how backups retain older data until backup expiry.
- A message can carry up to 4 files of at most 100 MB each, with or without text. JPEG, PNG, WebP, and GIF images show a preview that opens larger. Other files can only be downloaded.
- Everyone who can read the server can open a sent file. The server removes location and camera data from the four image formats. It does not change other files.
- A file is deleted with its message. The owner sets the space for files: 5 GB by default, and 0 turns uploads off. Chat works when the space is used up.
- Participants can react to any message, including their own, with any of 40 chosen emoji, and withdraw a reaction. Several different emoji per person are allowed. Everyone sees who reacted. An archived channel keeps its reactions and accepts no changes. Reactions do not mark a channel as unread. The terminal only shows them.
- Custom emoji, reaction notifications, and removing single reactions of others are not included.
- Participants can ask a question with 2 to 10 fixed answers in a text channel. A person can choose several answers and change or withdraw each vote. Everyone sees the number of votes and who voted for which answer. Only the author closes a poll, and this is final. The author, moderators, and the owner can delete it. A poll has no expiry date, but message retention also removes old polls. A new poll marks a channel as unread, votes do not. The terminal shows polls and votes in them, but does not create or close them.
- A poll cannot be edited. Anonymous votes, single-choice polls, a closing time, and notifications about votes are not included.
- Participants can search message text and file names, in one channel or in every text channel that they can read. A query has 3 to 100 characters and up to 8 words. At least one word must contain three consecutive letters or digits. It ignores letter case and Polish accents, and it matches parts of words. All words must occur in the text of a message, or all in the name of one file. Results start with the newest and open the conversation at the found message. Search does not cover nicknames or the contents of files, and it does not correct spelling. A search finds the question of a poll, not its answers.
- Rich embeds, threads, and direct messages are later scope unless separately approved. So are media players, image editing, and malware scanning of files.

## Voice communication

The first release includes voice channels, microphone/device selection where supported by the platform, per-participant volume, self-mute, deafen, speaking indicators, foreground push-to-talk, and reconnect after short network interruptions.

Clients remember the selected devices, push-to-talk, and the volume set for each person on that device. A remembered device that is not connected is replaced with the system default for that call. On phones the system chooses the audio device when a call starts, and a person can change it during the call. Android also offers an automatic choice that returns this decision to the system.

A microphone that was on continuously returns by itself when the connection comes back within ten seconds. It stays off after a longer gap, a forced mute, deafen, or a new voice grant, and in push-to-talk mode.

Desktop clients can add one key that works while another app is active. It is off until the person chooses it, and the client takes it from other apps only during a call. Global push-to-talk is verified separately on each desktop platform, including relevant OS permissions. Document support where testing proves it works. Any device-control limitation must be represented in the UI and platform support report.

One client has at most one active voice conversation. Joining a different conversation leaves the previous one. Saved servers use independent identities. Persistent background chat connections to other servers are outside the initial release.

Mobile Web supports chat and voice while the page is open and active. Behavior after screen lock or switching apps is tested and reported, but uninterrupted background voice is not an initial acceptance requirement. Native mobile clients later target reliable background calling.

Camera, screen sharing, recording, and streaming are deferred.

## Clients and language

Code, documentation, branch names, and commit titles are English. Application UI and the Astro landing page support English and Polish from the first implementation. Localize error states, setup, moderation, accessibility labels, and installation-facing UI as well as primary screens. Technical defaults: browser-language detection, a persistent language selector, and English fallback.

The initial supported products are:

- Responsive Web on desktop and mobile, including desktop Safari, Chrome/Edge, Firefox, Safari on iOS/iPadOS, and Chrome on Android.
- A native Rust application with a GPUI interface on Windows and Linux, using the same server contract as Web.
- An independent Astro project landing page containing product information, installation guidance, and download links. A self-hosted community opens the communicator directly.

The first private release supports macOS through Web. Record supported OS/browser versions, CPU architectures, and Linux distributions or desktop sessions in the first-release platform matrix after validation.

The repository includes native Android, iPhone, iPad, and macOS clients in development. Android uses Jetpack Compose. iPhone and iPad use SwiftUI, with client logic shared with Android through Kotlin Multiplatform. macOS uses SwiftUI and a Swift client. Physical-device and distribution acceptance are tracked in [Validation](validation.md#native-mobile-acceptance). Stabilization is deferred.

The [Stage 8 Rust/Ratatui terminal client](../apps/terminal/README.md) targets macOS, Linux, and Windows. It supports text chat and voice. It lists the files of messages and saves them, but does not send files or show pictures. It shows polls and votes in them, but does not create or close them. Staff can manage channels and moderate their current voice room after signing in with `--staff`. Owners can also manage moderator roles. Message editing and message deletion are outside the terminal client's scope.

## Privacy and distribution

The server administrator is trusted and can technically access persisted message contents. Transport encryption is required; end-to-end encryption is not promised.

There is no automatic external telemetry or mandatory central service. Diagnostic information stays local unless an operator deliberately exports and shares it.

The first release is distributed privately to friends with manual client updates. Apple signing access is available; Windows signing access is not. Public distribution and its signing requirements are a later release gate.

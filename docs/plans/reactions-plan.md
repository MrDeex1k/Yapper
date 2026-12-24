# Reactions: design and plan

Status: implemented on `feat/cc-attachments-reactions`. See the [verification record](../evidence/reactions.md).

## Scope

- Participants react with 40 chosen emoji. One list serves every client, and the server accepts nothing else. Each emoji has a Polish and an English name for screen readers.
- The quick choice is 👍 ❤️ 😂 😮 😢 🎉. "More" shows the whole list.
- Reactions appear under the message as an emoji with a count. The participant's own ones stand out. Choosing one adds or withdraws it, and the client can show who reacted.
- A person can add several different reactions to one message, including their own message.
- An archived channel shows its reactions and accepts no changes. A reaction disappears with its message. It does not mark a channel as unread.
- Web, GPUI, Android, iOS, and macOS add and show reactions. The terminal only shows them and names up to three people for each emoji.

Not included: custom emoji, notifications, and removing single reactions of other people.

## Approaches

| Choice          | Selected                                                | Rejected                                                                                         |
| --------------- | ------------------------------------------------------- | ------------------------------------------------------------------------------------------------ |
| Emoji           | A fixed list in `packages/api/reactions.json`           | Any emoji needs a full picker in five toolkits, and older systems show empty boxes for new ones. |
| Who reacted     | Names in the message itself                             | A separate request saves bytes, but every client would need another loading and error state.     |
| Synchronization | A new message revision and the `messages.changed` event | A separate reaction event is smaller, but it needs its own recovery after a lost connection.     |
| Change request  | The wanted state, `active: true` or `false`             | A toggle reverses the result when a request is repeated.                                         |
| Edit protection | A separate `bodyRevision` that only an edit changes     | With one revision, each reaction would reject the edit that the author is typing.                |

## Order

1. Server and contract.
2. Web, then Windows and Linux.
3. Android, iOS, and macOS.
4. Terminal.
5. Complete checks, backup and restore, and evidence. Stop.

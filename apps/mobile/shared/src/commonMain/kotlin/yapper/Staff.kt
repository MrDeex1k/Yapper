package yapper

import io.ktor.http.encodeURLQueryComponent
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put
import kotlin.math.roundToLong

data class StaffField(val label: String, val value: String = "", val kind: String = "text")
data class StaffOption(val label: String, val key: String, val subject: String = "", val fields: List<StaffField> = emptyList())
data class StaffItem(val title: String, val detail: String, val actions: List<StaffOption>)
data class StaffPage(val items: List<StaffItem>, val error: String? = null)
data class StaffResult(val value: String? = null, val error: String? = null)

fun staffSections(role: String): List<String> = when (role) {
    "owner" -> listOf("admissionSettings", "fileStorage", "manageChannels", "membersAndRoles", "participants", "moderationLog")
    "moderator" -> listOf("manageChannels", "participants", "moderationLog")
    else -> emptyList()
}

private fun JsonObject.text(key: String) = get(key)?.jsonPrimitive?.contentOrNull.orEmpty()
private fun JsonObject.number(key: String) = get(key)?.jsonPrimitive?.longOrNull ?: 0
private fun JsonObject.flag(key: String) = get(key)?.jsonPrimitive?.booleanOrNull == true

private const val GIGABYTE = 1024.0 * 1024 * 1024

private fun gigabytes(bytes: Long, locale: String): String {
    val text = (bytes / GIGABYTE).toString().removeSuffix(".0")
    return if (locale == "pl") text.replace('.', ',') else text
}

/** Bytes for a number of GB as people write it in either language. */
internal fun storageLimit(gigabytes: String): Long? = gigabytes.replace(',', '.').toDoubleOrNull()
    ?.takeIf { it in 0.0..1024.0 * 1024 }?.let { (it * GIGABYTE).roundToLong() }

fun MobileClient.channelStaffActions(channel: Channel, locale: String): List<StaffOption> {
    val member = state.membership ?: return emptyList()
    val role = member.participant.role
    if (role !in setOf("owner", "moderator")) return emptyList()
    fun t(key: String) = mobileText(locale, key)
    val siblings = member.channels.filter { it.categoryId == channel.categoryId && it.kind == channel.kind }
    val index = siblings.indexOfFirst { it.id == channel.id }
    if (index < 0) return emptyList()
    return buildList {
        add(StaffOption(t("rename"), "saveChannel", channel.id, listOf(StaffField("channelName", channel.name))))
        add(StaffOption(t("moveCategory"), "moveCategory", channel.id))
        if (index > 0) add(StaffOption(t("moveUp"), "channelUp", channel.id))
        if (index < siblings.lastIndex) add(StaffOption(t("moveDown"), "channelDown", channel.id))
        if (!channel.archived) add(StaffOption(t("archiveChannel"), "archiveChannel", channel.id))
        if (role == "owner") add(StaffOption(t("deleteChannel"), "deleteChannel", channel.id))
    }
}

fun MobileClient.voiceStaffActions(identity: String, channel: String, locale: String, completion: (StaffPage) -> Unit) {
    val actor = state.membership?.participant ?: return completion(StaffPage(emptyList(), "access_denied"))
    val id = identity.substringBefore(':')
    if (id == actor.id || actor.role !in setOf("owner", "moderator")) return completion(StaffPage(emptyList()))
    staffRequest("/api/v1/participants?target=${id.encodeURLQueryComponent()}", null, "GET") { raw, error ->
        val member = raw?.let { wire.parseToJsonElement(it).jsonObject["members"]?.jsonArray?.firstOrNull()?.jsonObject }
        if (member == null || member.flag("banned") || member.text("role") == "owner" ||
            actor.role == "moderator" && member.text("role") != "participant") {
            completion(StaffPage(emptyList(), error))
            return@staffRequest
        }
        val muted = member.flag("micMuted")
        val options = listOf(
            StaffOption(mobileText(locale, if (muted) "unmuteMember" else "muteMember"), if (muted) "mod:unmute" else "mod:mute", id),
            StaffOption(mobileText(locale, "removeFromVoice"), "removeFromVoice", id,
                listOf(StaffField("", channel, "hidden"), StaffField("", identity, "hidden"))),
        )
        completion(StaffPage(listOf(StaffItem(member.text("nickname"), "", options))))
    }
}

fun MobileClient.staffPage(section: String, cursor: String, locale: String, completion: (StaffPage) -> Unit) =
    filteredStaffPage(section, cursor, "", "", locale, completion)

fun MobileClient.filteredStaffPage(section: String, cursor: String, search: String, role: String, locale: String, completion: (StaffPage) -> Unit) {
    if (section !in staffSections(state.membership?.participant?.role.orEmpty())) return completion(StaffPage(emptyList(), "access_denied"))
    fun t(key: String) = mobileText(locale, key)
    val member = state.membership ?: return
    val owner = member.participant.role == "owner"
    if (section == "manageChannels") {
        val items = buildList {
            add(StaffItem(t("manageChannels"), "", listOf(
                StaffOption(t("newCategory"), "newCategory", fields = listOf(StaffField("categoryName"))),
                StaffOption(t("newChannel"), "newText", fields = listOf(StaffField("channelName"))),
                StaffOption(t("newVoiceChannel"), "newVoice", fields = listOf(StaffField("channelName"))),
            )))
            member.categories.forEach { group ->
                add(StaffItem(group.name, t("category"), listOf(
                    StaffOption(t("edit"), "saveCategory", group.id, listOf(StaffField("categoryName", group.name))),
                    StaffOption(t("moveUp"), "categoryUp", group.id),
                    StaffOption(t("moveDown"), "categoryDown", group.id),
                )))
            }
            member.channels.forEach { channel ->
                val group = member.categories.find { it.id == channel.categoryId }?.name
                add(StaffItem(channel.name, listOfNotNull(
                    t(if (channel.kind == "voice") "voiceChannels" else "textChannels"), group,
                    t("archived").takeIf { channel.archived },
                ).joinToString(" · "), channelStaffActions(channel, locale)))
            }
        }
        completion(StaffPage(items))
        return
    }
    val path = when (section) {
        "admissionSettings" -> "/api/v1/invitations"
        "fileStorage" -> "/api/v1/attachment-storage"
        "participants" -> "/api/v1/participants" + if (cursor.isEmpty()) "" else "?after=$cursor"
        "membersAndRoles" -> "/api/v1/participants?view=roles&after=$cursor&q=${search.encodeURLQueryComponent()}&role=${role.encodeURLQueryComponent()}"
        "moderationLog" -> "/api/v1/moderation/audit"
        else -> return
    }
    staffRequest(path, null, "GET", refreshAdmission = section == "admissionSettings") { raw, error ->
        if (raw == null) {
            completion(StaffPage(emptyList(), error))
            return@staffRequest
        }
        val data = wire.parseToJsonElement(raw).jsonObject
        val items = when (section) {
            "admissionSettings" -> buildList {
                val open = state.installation?.openAdmission == true
                add(StaffItem(t(if (open) "openAdmission" else "invitationOnly"), "", listOf(
                    StaffOption(t(if (open) "closeAdmission" else "openAdmissionAction"), if (open) "close" else "open"),
                    StaffOption(t("inviteFriend"), "invite", fields = listOf(
                        StaffField("invitationHours", "24", "number"), StaffField("invitationUses", "1", "number"),
                    )),
                    StaffOption(t("messageRetention"), "retention", fields = listOf(StaffField("retentionDays", "", "number"))),
                    StaffOption(t("newModerator"), "provisionModerator", fields = listOf(
                        StaffField("username"), StaffField("password", kind = "password"),
                    )),
                )))
                data["invitations"]?.jsonArray.orEmpty().forEach { value ->
                    val row = value.jsonObject
                    add(StaffItem(t("invitation"), row.text("createdAt"), if (row.flag("revoked"))
                        emptyList() else listOf(StaffOption(t("revoke"), "revokeInvite", row.text("id")))))
                }
            }
            "fileStorage" -> {
                val limit = data.number("limitBytes")
                listOf(StaffItem("${t("fileStorageUsed")}: ${fileSize(data.number("usedBytes"), locale)} / ${fileSize(limit, locale)}",
                    t("fileStorageHint"), listOf(StaffOption(t("edit"), "fileStorage",
                        fields = listOf(StaffField("fileStorageLimit", gigabytes(limit, locale), "decimal"))))))
            }
            "membersAndRoles" -> buildList {
                data["members"]?.jsonArray.orEmpty().forEach { value ->
                    val row = value.jsonObject
                    val roleKey = row.text("role")
                    val mod = roleKey == "moderator"
                    add(StaffItem(row.text("nickname"), "${t(roleKey)} · ${row.text("id")}", listOf(
                        StaffOption(t(if (mod) "revokeModerator" else "grantModerator"), if (mod) "mod:revoke_moderator" else "mod:grant_moderator", row.text("id")),
                    )))
                }
                val next = data.text("next")
                if (next.isNotEmpty()) add(StaffItem(t(section), "", listOf(StaffOption(t("more"), "more", next))))
            }
            "participants" -> buildList {
                data["members"]?.jsonArray.orEmpty().forEach { value ->
                    val row = value.jsonObject
                    val id = row.text("id")
                    val role = row.text("role")
                    val mayAct = id != member.participant.id && role != "owner" &&
                        (owner || role == "participant")
                    add(StaffItem(row.text("nickname"), t(role), if (!mayAct) emptyList() else buildList {
                        add(StaffOption(t("kick"), "mod:kick", id))
                        add(StaffOption(t(if (row.flag("banned")) "unban" else "ban"),
                            if (row.flag("banned")) "mod:unban" else "mod:ban", id))
                        if (row.flag("canBlockIp") && !row.flag("ipBlocked")) add(StaffOption(t("banIp"), "mod:banIp", id))
                        add(StaffOption(t(if (row.flag("micMuted")) "unmuteMember" else "muteMember"),
                            if (row.flag("micMuted")) "mod:unmute" else "mod:mute", id))
                        if (owner && row.flag("registered")) add(StaffOption(t("resetPassword"), "resetPassword", id,
                            listOf(StaffField("newPassword", kind = "password"))))
                    }))
                }
                val next = data.text("next")
                if (next.isNotEmpty()) add(StaffItem(t("participants"), "", listOf(StaffOption(t("more"), "more", next))))
            }
            else -> data["events"]?.jsonArray.orEmpty().map { row ->
                val event = row.jsonObject
                val outcome = event.text("outcome")
                val title = t("audit:" + event.text("action")) + if (outcome.isEmpty()) "" else " · " + t("outcome:$outcome")
                StaffItem(title, event.text("createdAt"), emptyList())
            }
        }
        completion(StaffPage(items))
    }
}

fun MobileClient.applyStaff(option: StaffOption, values: List<String>, completion: (StaffResult) -> Unit) {
    fun value(index: Int) = values.getOrNull(index)?.trim().orEmpty()
    val id = option.subject
    var method = "POST"
    val password = when (option.key) {
        "provisionModerator" -> values.getOrNull(1).orEmpty()
        "resetPassword" -> values.getOrNull(0).orEmpty()
        else -> null
    }
    if (password != null && codePoints(password) !in 12..128) {
        completion(StaffResult(error = "invalid_password"))
        return
    }
    val body = buildJsonObject {
        when (option.key) {
            "open", "close" -> put("openAdmission", option.key == "open")
            "invite" -> {
                put("expiresInHours", value(0).toIntOrNull() ?: 24)
                put("maxUses", value(1).toIntOrNull() ?: 1)
            }
            "retention" -> {
                val days = value(0).toIntOrNull()
                if (days == null || days !in 0..36500) {
                    completion(StaffResult(error = "invalid_request"))
                    return
                }
                put("days", days)
            }
            "fileStorage" -> {
                val limit = storageLimit(value(0))
                if (limit == null) {
                    completion(StaffResult(error = "fileStorageInvalid"))
                    return
                }
                put("limitBytes", limit)
            }
            "provisionModerator" -> {
                put("username", value(0))
                put("password", password)
            }
            "resetPassword" -> put("password", password)
            "newCategory", "saveCategory", "saveChannel" -> put("name", value(0))
            "removeFromVoice" -> { put("channelId", option.fields[0].value); put("mediaIdentity", option.fields[1].value) }
            "moveCategory" -> put("categoryId", value(0))
            "newText", "newVoice" -> {
                put("name", value(0))
                put("kind", if (option.key == "newText") "text" else "voice")
            }
            "categoryUp", "channelUp" -> put("direction", -1)
            "categoryDown", "channelDown" -> put("direction", 1)
            else -> if (option.key.startsWith("mod:")) {
                val action = option.key.substringAfter(':')
                put("action", if (action == "banIp") "ban" else action)
                if (action == "banIp") put("blockIp", true)
            }
        }
    }
    val path = when (option.key) {
        "open", "close" -> "/api/v1/admission"
        "invite" -> "/api/v1/invitations"
        "revokeInvite" -> "/api/v1/invitations/$id/revoke"
        "retention" -> "/api/v1/message-retention"
        "fileStorage" -> "/api/v1/attachment-storage"
        "provisionModerator" -> "/api/v1/moderators"
        "newCategory" -> "/api/v1/categories"
        "saveCategory" -> "/api/v1/categories/$id"
        "categoryUp", "categoryDown" -> "/api/v1/categories/$id/move"
        "newText", "newVoice" -> "/api/v1/channels"
        "saveChannel", "moveCategory" -> {
            method = "PATCH"
            "/api/v1/channels/$id"
        }
        "channelUp", "channelDown" -> "/api/v1/channels/$id/move"
        "archiveChannel" -> "/api/v1/channels/$id/archive"
        "deleteChannel" -> "/api/v1/channels/$id/delete"
        "resetPassword" -> "/api/v1/participants/$id/password"
        "removeFromVoice" -> "/api/v1/participants/$id/remove-from-voice"
        else -> if (option.key.startsWith("mod:")) "/api/v1/participants/$id/moderate" else return
    }
    staffRequest(path, body.toString(), method) { reply, error ->
        val result = when {
            error != null || reply == null -> StaffResult(error = error ?: "network_error")
            option.key == "removeFromVoice" -> {
                val removed = runCatching { wire.parseToJsonElement(reply).jsonObject["removed"]?.jsonPrimitive?.booleanOrNull }.getOrNull()
                StaffResult(error = when (removed) {
                    true -> null
                    false -> "voiceTargetGone"
                    null -> "invalid_request"
                })
            }
            option.key == "invite" -> StaffResult(wire.parseToJsonElement(reply).jsonObject.text("token"))
            else -> StaffResult()
        }
        completion(result)
    }
}

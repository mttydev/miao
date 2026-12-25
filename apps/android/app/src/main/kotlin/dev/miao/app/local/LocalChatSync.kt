package dev.miao.app.local

import dev.miao.core.CanonicalJson
import dev.miao.core.HubChatGroupSync
import dev.miao.core.HubChatMessageSync
import dev.miao.core.HubChatSessionSync
import dev.miao.core.HubChatSyncResult
import dev.miao.core.JsonValue
import java.util.Locale

data class LocalChatSyncMeta(
    val accountKey: String = "",
    val lastSyncedAt: Long = 0L,
    val deletedSessions: Map<String, Long> = emptyMap(),
    val deletedGroups: Map<String, Long> = emptyMap(),
    val groupUpdatedAt: Map<String, Long> = emptyMap(),
    val dirtySessionIDs: Set<String> = emptySet(),
    val dirtyGroupIDs: Set<String> = emptySet(),
) {
    fun toJson(): JsonValue = JsonValue.obj(
        "accountKey" to JsonValue.of(accountKey),
        "lastSyncedAt" to JsonValue.of(lastSyncedAt),
        "deletedSessions" to JsonValue.Obj(deletedSessions.mapValues { JsonValue.of(it.value) }),
        "deletedGroups" to JsonValue.Obj(deletedGroups.mapValues { JsonValue.of(it.value) }),
        "groupUpdatedAt" to JsonValue.Obj(groupUpdatedAt.mapValues { JsonValue.of(it.value) }),
        "dirtySessionIDs" to JsonValue.Arr(dirtySessionIDs.sorted().map { JsonValue.of(it) }),
        "dirtyGroupIDs" to JsonValue.Arr(dirtyGroupIDs.sorted().map { JsonValue.of(it) }),
    )

    companion object {
        fun fromJson(value: JsonValue): LocalChatSyncMeta {
            fun readLongMap(node: JsonValue?): Map<String, Long> {
                val obj = node as? JsonValue.Obj ?: return emptyMap()
                return buildMap {
                    for ((k, v) in obj.entries) {
                        val key = k.trim().lowercase(Locale.ROOT)
                        val ts = v.long
                        if (key.isNotEmpty() && ts != null && ts > 0L) put(key, ts)
                    }
                }
            }

            fun readIdSet(node: JsonValue?): Set<String> =
                (node?.array ?: emptyList())
                    .mapNotNull { it.string?.trim()?.lowercase(Locale.ROOT)?.takeIf(String::isNotEmpty) }
                    .toSet()

            return LocalChatSyncMeta(
                accountKey = value["accountKey"]?.string.orEmpty(),
                lastSyncedAt = value["lastSyncedAt"]?.long ?: 0L,
                deletedSessions = readLongMap(value["deletedSessions"]),
                deletedGroups = readLongMap(value["deletedGroups"]),
                groupUpdatedAt = readLongMap(value["groupUpdatedAt"]),
                dirtySessionIDs = readIdSet(value["dirtySessionIDs"]),
                dirtyGroupIDs = readIdSet(value["dirtyGroupIDs"]),
            )
        }
    }
}

object LocalChatSyncEngine {
    const val MAX_SESSION_WIRE_BYTES: Int = 1_200_000
    const val MAX_BATCH_SESSIONS: Int = 40
    const val MAX_BATCH_BYTES: Int = 3_000_000
    const val TOMBSTONE_RETENTION_MS: Long = 30L * 24L * 60L * 60L * 1000L

    fun normalizeID(raw: String): String = raw.trim().lowercase(Locale.ROOT)

    fun toWireGroup(group: LocalSessionGroup, updatedAt: Long): HubChatGroupSync {
        val ts = maxOf(1L, updatedAt)
        return HubChatGroupSync(
            id = normalizeID(group.id),
            name = group.name,
            createdAt = ts,
            updatedAt = ts,
            deletedAt = null,
        )
    }

    fun toWireSession(
        session: LocalSession,
        maxBytes: Int = MAX_SESSION_WIRE_BYTES,
    ): HubChatSessionSync {
        val updated = maxOf(1L, session.updated)
        val created = session.created?.takeIf { it > 0L } ?: updated
        val baseMessages = session.messages.map { msg ->
            HubChatMessageSync(
                id = normalizeID(msg.id),
                role = msg.role.wire,
                text = msg.text,
                toolName = msg.toolName,
                images = msg.images,
                files = msg.files,
                attachmentContext = msg.attachmentContext,
            )
        }
        val candidate = HubChatSessionSync(
            id = normalizeID(session.id),
            title = session.title,
            groupId = session.groupID?.let(::normalizeID)?.takeIf(String::isNotEmpty),
            createdAt = created,
            updatedAt = updated,
            lastInputAt = session.lastInputAt,
            archivedAt = session.archivedAt,
            deletedAt = null,
            messages = baseMessages,
        )
        if (CanonicalJson.encodeBytes(candidate.toJson()).size <= maxBytes) {
            return candidate
        }
        // Keep full text & metadata synced even when a chat contains large inline images.
        val stripped = candidate.copy(
            messages = baseMessages.map { it.copy(images = emptyList()) },
        )
        return stripped
    }

    data class MergeResult(
        val groups: List<LocalSessionGroup>,
        val sessions: List<LocalSession>,
        val meta: LocalChatSyncMeta,
        val changed: Boolean,
    )

    fun merge(
        localGroups: List<LocalSessionGroup>,
        localSessions: List<LocalSession>,
        meta: LocalChatSyncMeta,
        remote: HubChatSyncResult,
        activeStreamingIDs: Set<String> = emptySet(),
    ): MergeResult {
        val streamingNormalized = activeStreamingIDs.map(::normalizeID).toSet()
        var changed = false

        val groupsByKey = LinkedHashMap<String, LocalSessionGroup>()
        for (g in localGroups) {
            groupsByKey[normalizeID(g.id)] = g
        }
        val deletedGroups = meta.deletedGroups.toMutableMap()
        val groupUpdatedAt = meta.groupUpdatedAt.toMutableMap()
        val dirtyGroups = meta.dirtyGroupIDs.toMutableSet()

        for (rg in remote.groups) {
            val key = normalizeID(rg.id)
            if (key.isEmpty()) continue
            val existing = groupsByKey[key]
            val localDeletedAt = deletedGroups[key] ?: 0L
            val localUpdated = groupUpdatedAt[key] ?: 0L
            val remoteDeleted = rg.deletedAt

            if (remoteDeleted != null && remoteDeleted > 0L) {
                if (rg.updatedAt >= localUpdated && rg.updatedAt >= localDeletedAt) {
                    if (existing != null) {
                        groupsByKey.remove(key)
                        changed = true
                    }
                    deletedGroups[key] = maxOf(remoteDeleted, rg.updatedAt)
                    groupUpdatedAt.remove(key)
                    dirtyGroups.remove(key)
                }
            } else {
                if (localDeletedAt > rg.updatedAt) {
                    continue
                }
                if (existing == null) {
                    groupsByKey[key] = LocalSessionGroup(id = key, name = rg.name.ifBlank { "未命名分组" })
                    groupUpdatedAt[key] = maxOf(1L, rg.updatedAt)
                    deletedGroups.remove(key)
                    dirtyGroups.remove(key)
                    changed = true
                } else if (rg.updatedAt > localUpdated || (rg.updatedAt == localUpdated && rg.name.isNotBlank() && rg.name != existing.name)) {
                    val resolvedName = rg.name.ifBlank { existing.name }
                    if (resolvedName != existing.name) {
                        groupsByKey[key] = existing.copy(name = resolvedName)
                        changed = true
                    }
                    groupUpdatedAt[key] = maxOf(1L, rg.updatedAt)
                    deletedGroups.remove(key)
                    dirtyGroups.remove(key)
                } else if (rg.updatedAt == localUpdated) {
                    dirtyGroups.remove(key)
                }
            }
        }

        val validGroupKeys = groupsByKey.keys.toSet()

        val sessionsByKey = LinkedHashMap<String, LocalSession>()
        for (s in localSessions) {
            sessionsByKey[normalizeID(s.id)] = s
        }
        val deletedSessions = meta.deletedSessions.toMutableMap()
        val dirtySessions = meta.dirtySessionIDs.toMutableSet()

        for (rs in remote.sessions) {
            val key = normalizeID(rs.id)
            if (key.isEmpty()) continue
            if (key in streamingNormalized) continue
            val existing = sessionsByKey[key]
            val localDeletedAt = deletedSessions[key] ?: 0L
            val localUpdated = existing?.updated ?: 0L
            val remoteDeleted = rs.deletedAt

            if (remoteDeleted != null && remoteDeleted > 0L) {
                if (rs.updatedAt >= localUpdated && rs.updatedAt >= localDeletedAt) {
                    if (existing != null) {
                        sessionsByKey.remove(key)
                        changed = true
                    }
                    deletedSessions[key] = maxOf(remoteDeleted, rs.updatedAt)
                    dirtySessions.remove(key)
                }
            } else {
                if (localDeletedAt > rs.updatedAt) {
                    continue
                }
                if (rs.messages.isEmpty()) continue
                val remoteWins = existing == null ||
                    rs.updatedAt > localUpdated ||
                    (rs.updatedAt == localUpdated && rs.messages.size > existing.messages.size)
                if (remoteWins) {
                    val resolvedGroupID = rs.groupId?.let(::normalizeID)?.takeIf { it in validGroupKeys }
                        ?.let { groupsByKey[it]?.id ?: it }
                    val localMessages = rs.messages.mapNotNull { m ->
                        val role = LocalMessage.Role.fromWire(m.role) ?: return@mapNotNull null
                        LocalMessage(
                            id = m.id,
                            role = role,
                            text = m.text,
                            toolName = m.toolName,
                            images = m.images,
                            files = m.files,
                            modelImages = emptyList(),
                            attachmentContext = m.attachmentContext,
                        )
                    }
                    val targetID = existing?.id ?: key
                    val resolvedTitle = rs.title.ifBlank {
                        localMessages.firstOrNull { it.role == LocalMessage.Role.User }?.text?.take(30).orEmpty()
                    }
                    sessionsByKey[key] = LocalSession(
                        id = targetID,
                        title = resolvedTitle,
                        messages = localMessages,
                        updated = rs.updatedAt,
                        groupID = resolvedGroupID,
                        created = rs.createdAt.takeIf { it > 0L } ?: rs.updatedAt,
                        lastInputAt = rs.lastInputAt ?: rs.updatedAt,
                        archivedAt = rs.archivedAt,
                    )
                    deletedSessions.remove(key)
                    dirtySessions.remove(key)
                    changed = true
                } else if (rs.updatedAt == localUpdated && existing != null && rs.messages.size == existing.messages.size) {
                    dirtySessions.remove(key)
                }
            }
        }

        // Clean up any local sessions pointing to groups deleted remotely.
        val cleanedSessions = sessionsByKey.values.map { s ->
            val gid = s.groupID?.let(::normalizeID)
            if (gid != null && gid !in validGroupKeys) {
                changed = true
                s.copy(groupID = null)
            } else {
                s
            }
        }.sortedByDescending { it.updated }

        // Prune tombstones older than retention window after syncing.
        val cutoff = remote.serverTime - TOMBSTONE_RETENTION_MS
        val prunedDeletedSessions = deletedSessions.filterValues { it >= cutoff }
        val prunedDeletedGroups = deletedGroups.filterValues { it >= cutoff }

        val nextMeta = meta.copy(
            lastSyncedAt = maxOf(meta.lastSyncedAt, remote.serverTime),
            deletedSessions = prunedDeletedSessions,
            deletedGroups = prunedDeletedGroups,
            groupUpdatedAt = groupUpdatedAt.filterKeys { it in validGroupKeys },
            dirtySessionIDs = dirtySessions,
            dirtyGroupIDs = dirtyGroups,
        )

        return MergeResult(
            groups = groupsByKey.values.toList(),
            sessions = cleanedSessions,
            meta = nextMeta,
            changed = changed,
        )
    }
}

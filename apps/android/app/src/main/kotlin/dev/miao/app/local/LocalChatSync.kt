package dev.miao.app.local

import dev.miao.core.CanonicalJson
import dev.miao.core.HubChatGroupSync
import dev.miao.core.HubChatMessageSync
import dev.miao.core.HubChatSessionSync
import dev.miao.core.HubChatSyncResult
import dev.miao.core.JsonValue
import java.security.MessageDigest
import java.util.Base64
import java.util.Locale

data class LocalChatSyncMeta(
    val accountKey: String = "",
    val lastSyncedAt: Long = 0L,
    val deletedSessions: Map<String, Long> = emptyMap(),
    val deletedGroups: Map<String, Long> = emptyMap(),
    val groupUpdatedAt: Map<String, Long> = emptyMap(),
    val dirtySessionIDs: Set<String> = emptySet(),
    val dirtyGroupIDs: Set<String> = emptySet(),
    val fileSyncVersion: Int = 0,
    val pendingFileRefs: Map<String, String> = emptyMap(),
) {
    fun toJson(): JsonValue = JsonValue.obj(
        "accountKey" to JsonValue.of(accountKey),
        "lastSyncedAt" to JsonValue.of(lastSyncedAt),
        "deletedSessions" to JsonValue.Obj(deletedSessions.mapValues { JsonValue.of(it.value) }),
        "deletedGroups" to JsonValue.Obj(deletedGroups.mapValues { JsonValue.of(it.value) }),
        "groupUpdatedAt" to JsonValue.Obj(groupUpdatedAt.mapValues { JsonValue.of(it.value) }),
        "dirtySessionIDs" to JsonValue.Arr(dirtySessionIDs.sorted().map { JsonValue.of(it) }),
        "dirtyGroupIDs" to JsonValue.Arr(dirtyGroupIDs.sorted().map { JsonValue.of(it) }),
        "fileSyncVersion" to JsonValue.of(fileSyncVersion.toLong()),
        "pendingFileRefs" to JsonValue.Obj(pendingFileRefs.mapValues { JsonValue.of(it.value) }),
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

            fun readStringMap(node: JsonValue?): Map<String, String> {
                val obj = node as? JsonValue.Obj ?: return emptyMap()
                return buildMap {
                    for ((k, v) in obj.entries) {
                        val key = LocalChatSyncEngine.normalizeSyncRelativePath(k) ?: continue
                        val sha = LocalChatSyncEngine.normalizeSha256(v.string ?: continue) ?: continue
                        put(key, sha)
                    }
                }
            }

            return LocalChatSyncMeta(
                accountKey = value["accountKey"]?.string.orEmpty(),
                lastSyncedAt = value["lastSyncedAt"]?.long ?: 0L,
                deletedSessions = readLongMap(value["deletedSessions"]),
                deletedGroups = readLongMap(value["deletedGroups"]),
                groupUpdatedAt = readLongMap(value["groupUpdatedAt"]),
                dirtySessionIDs = readIdSet(value["dirtySessionIDs"]),
                dirtyGroupIDs = readIdSet(value["dirtyGroupIDs"]),
                fileSyncVersion = (value["fileSyncVersion"]?.long ?: 0L).toInt(),
                pendingFileRefs = readStringMap(value["pendingFileRefs"]),
            )
        }
    }
}

object LocalChatSyncEngine {
    const val MAX_SESSION_WIRE_BYTES: Int = 1_200_000
    const val MAX_BATCH_SESSIONS: Int = 40
    const val MAX_BATCH_BYTES: Int = 3_000_000
    const val TOMBSTONE_RETENTION_MS: Long = 30L * 24L * 60L * 60L * 1000L
    const val MAX_SYNC_FILE_BYTES: Int = 25 * 1024 * 1024
    const val MAX_INLINE_BLOB_BYTES: Int = 64 * 1024
    const val CURRENT_FILE_SYNC_VERSION: Int = 2

    fun normalizeSha256(raw: String): String? {
        val clean = raw.trim().lowercase(Locale.ROOT)
        if (clean.length != 64) return null
        return if (clean.all { it in '0'..'9' || it in 'a'..'f' }) clean else null
    }

    fun sha256Hex(bytes: ByteArray): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(bytes)
        val out = StringBuilder(64)
        for (b in digest) {
            val v = b.toInt() and 0xFF
            out.append("0123456789abcdef"[v ushr 4])
            out.append("0123456789abcdef"[v and 0x0F])
        }
        return out.toString()
    }

    fun referencedFiles(session: LocalSession): List<String> {
        val seen = LinkedHashSet<String>()
        session.messages.forEachIndexed { idx, msg ->
            val paths = if (msg.files.isNotEmpty() || msg.role != LocalMessage.Role.Assistant) {
                msg.files
            } else {
                extractLegacyToolFiles(session.messages, idx)
            }
            for (raw in paths) {
                normalizeSyncRelativePath(raw)?.let { seen.add(it) }
            }
        }
        return seen.toList()
    }

    val SYNCABLE_TOOL_NAMES: Set<String> = setOf(
        "write_file",
        "create_pptx",
        "create_docx",
        "create_xlsx",
        "create_pdf",
        "merge_pdf",
        "split_pdf",
        "pdf_to_images",
        "rename_file",
        "create_zip",
        "generate_image",
        "render_image",
    )

    fun normalizeID(raw: String): String = raw.trim().lowercase(Locale.ROOT)

    fun normalizeSyncRelativePath(raw: String): String? {
        val cleaned = raw.trim().replace('\\', '/').removePrefix("./")
        if (cleaned.isEmpty() || cleaned.length > 240) return null
        if (cleaned.startsWith("/") || cleaned.contains('\u0000')) return null
        if (cleaned.length >= 2 && cleaned[0].isLetter() && cleaned[1] == ':') return null
        val segments = cleaned.split('/')
        if (segments.any { it.isEmpty() || it == "." || it == ".." }) return null
        return segments.joinToString("/")
    }

    fun extractLegacyToolFiles(messages: List<LocalMessage>, assistantIndex: Int): List<String> {
        if (assistantIndex <= 0 || assistantIndex >= messages.size) return emptyList()
        val legacy = mutableListOf<String>()
        var idx = assistantIndex - 1
        while (idx >= 0) {
            val prev = messages[idx]
            if (prev.role == LocalMessage.Role.User) break
            if (prev.role == LocalMessage.Role.Tool && prev.toolName in SYNCABLE_TOOL_NAMES) {
                for (prefix in listOf("已写入 ", "已生成 ", "已渲染 ")) {
                    if (prev.text.startsWith(prefix)) {
                        val end = prev.text.indexOf('（').takeIf { it > prefix.length } ?: prev.text.indexOf('(')
                        if (end > prefix.length) {
                            val name = prev.text.substring(prefix.length, end).trim()
                            if (name.isNotEmpty() && name !in legacy) legacy.add(0, name)
                        }
                    }
                }
            }
            idx -= 1
        }
        return legacy
    }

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
        fileLoader: ((String) -> ByteArray?)? = null,
        fileRefResolver: ((String) -> String?)? = null,
    ): HubChatSessionSync {
        val updated = maxOf(1L, session.updated)
        val created = session.created?.takeIf { it > 0L } ?: updated
        val baseMessages = session.messages.mapIndexed { idx, msg ->
            val resolvedFiles = if (msg.files.isNotEmpty() || msg.role != LocalMessage.Role.Assistant) {
                msg.files
            } else {
                extractLegacyToolFiles(session.messages, idx)
            }
            val blobs = if (fileLoader != null && resolvedFiles.isNotEmpty()) {
                buildMap {
                    for (rawPath in resolvedFiles) {
                        val rel = normalizeSyncRelativePath(rawPath) ?: continue
                        if (containsKey(rel)) continue
                        val bytes = runCatching { fileLoader(rel) }.getOrNull() ?: continue
                        if (bytes.isEmpty() || bytes.size > MAX_INLINE_BLOB_BYTES) continue
                        put(rel, Base64.getEncoder().encodeToString(bytes))
                    }
                }
            } else {
                emptyMap()
            }
            val refs = if (fileRefResolver != null && resolvedFiles.isNotEmpty()) {
                buildMap {
                    for (rawPath in resolvedFiles) {
                        val rel = normalizeSyncRelativePath(rawPath) ?: continue
                        if (containsKey(rel)) continue
                        val sha = runCatching { fileRefResolver(rel) }.getOrNull()?.let(::normalizeSha256) ?: continue
                        put(rel, sha)
                    }
                }
            } else {
                emptyMap()
            }
            HubChatMessageSync(
                id = normalizeID(msg.id),
                role = msg.role.wire,
                text = msg.text,
                toolName = msg.toolName,
                images = msg.images,
                files = resolvedFiles,
                fileBlobs = blobs,
                fileRefs = refs,
                attachmentContext = msg.attachmentContext,
                createdAtMs = msg.createdAtMs,
            )
        }

        fun makeCandidate(messages: List<HubChatMessageSync>) = HubChatSessionSync(
            id = normalizeID(session.id),
            title = session.title,
            groupId = session.groupID?.let(::normalizeID)?.takeIf(String::isNotEmpty),
            createdAt = created,
            updatedAt = updated,
            lastInputAt = session.lastInputAt,
            archivedAt = session.archivedAt,
            deletedAt = null,
            messages = messages,
        )

        val full = makeCandidate(baseMessages)
        if (CanonicalJson.encodeBytes(full.toJson()).size <= maxBytes) return full

        // Step 1: Drop larger file blobs (> 128 KB raw) while preserving small text/svg/md files and inline images.
        val compactBlobs = makeCandidate(
            baseMessages.map { m ->
                m.copy(fileBlobs = m.fileBlobs.filterValues { it.length <= 175_000 })
            },
        )
        if (CanonicalJson.encodeBytes(compactBlobs.toJson()).size <= maxBytes) return compactBlobs

        // Step 2: Drop all file blobs while keeping inline images.
        val withoutBlobs = makeCandidate(baseMessages.map { it.copy(fileBlobs = emptyMap()) })
        if (CanonicalJson.encodeBytes(withoutBlobs.toJson()).size <= maxBytes) return withoutBlobs

        // Step 3: Preserve full conversation text & metadata when images also exceed wire budget.
        return makeCandidate(baseMessages.map { it.copy(images = emptyList(), fileBlobs = emptyMap()) })
    }

    data class MergeResult(
        val groups: List<LocalSessionGroup>,
        val sessions: List<LocalSession>,
        val meta: LocalChatSyncMeta,
        val changed: Boolean,
        val materializedFiles: Boolean = false,
        val pendingFileRefs: Map<String, String> = emptyMap(),
    )

    private fun decodeBlobBytes(raw: String): ByteArray? {
        val cleaned = raw.trim()
        if (cleaned.isEmpty()) return null
        return runCatching { Base64.getDecoder().decode(cleaned) }.getOrNull()
            ?: runCatching { Base64.getUrlDecoder().decode(cleaned) }.getOrNull()
    }

    fun merge(
        localGroups: List<LocalSessionGroup>,
        localSessions: List<LocalSession>,
        meta: LocalChatSyncMeta,
        remote: HubChatSyncResult,
        activeStreamingIDs: Set<String> = emptySet(),
        fileWriter: ((String, ByteArray) -> Boolean)? = null,
    ): MergeResult {
        val streamingNormalized = activeStreamingIDs.map(::normalizeID).toSet()
        var changed = false
        var materializedAny = false
        val pendingFileRefs = LinkedHashMap<String, String>()
        val pendingFileRefUpdatedAt = HashMap<String, Long>()
        val materializedBlobUpdatedAt = HashMap<String, Long>()
        val localLatestUpdatedByFile = HashMap<String, Long>()
        for (session in localSessions) {
            for (rel in referencedFiles(session)) {
                val prev = localLatestUpdatedByFile[rel] ?: 0L
                if (session.updated > prev) localLatestUpdatedByFile[rel] = session.updated
            }
        }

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

                // Materialize inline file blobs and record cloud fileRefs for download,
                // letting only the newest session own each workspace path so older sessions
                // never clobber a newer image/file sharing the same filename.
                for (m in rs.messages) {
                    if (fileWriter != null) {
                        for ((rawPath, b64) in m.fileBlobs) {
                            val rel = normalizeSyncRelativePath(rawPath) ?: continue
                            val localNewest = localLatestUpdatedByFile[rel] ?: 0L
                            val prevBlobUpdated = materializedBlobUpdatedAt[rel] ?: 0L
                            if (rs.updatedAt < localNewest || rs.updatedAt < prevBlobUpdated) continue
                            val bytes = decodeBlobBytes(b64) ?: continue
                            if (bytes.isEmpty() || bytes.size > MAX_SYNC_FILE_BYTES) continue
                            materializedBlobUpdatedAt[rel] = rs.updatedAt
                            if (runCatching { fileWriter(rel, bytes) }.getOrDefault(false)) {
                                materializedAny = true
                            }
                        }
                    }
                    for ((rawPath, rawSha) in m.fileRefs) {
                        val rel = normalizeSyncRelativePath(rawPath) ?: continue
                        val sha = normalizeSha256(rawSha) ?: continue
                        val localNewest = localLatestUpdatedByFile[rel] ?: 0L
                        val prevRefUpdated = pendingFileRefUpdatedAt[rel] ?: 0L
                        if (rs.updatedAt >= localNewest && rs.updatedAt >= prevRefUpdated) {
                            pendingFileRefs[rel] = sha
                            pendingFileRefUpdatedAt[rel] = rs.updatedAt
                        }
                    }
                }

                val remoteWins = existing == null ||
                    rs.updatedAt > localUpdated ||
                    (rs.updatedAt == localUpdated && rs.messages.size > existing.messages.size) ||
                    (rs.updatedAt == localUpdated && rs.archivedAt != existing.archivedAt)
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
                            createdAtMs = m.createdAtMs,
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
                } else if (existing != null) {
                    // Backfill missing files/images from remote messages when timestamps matched.
                    val remoteById = rs.messages.associateBy { normalizeID(it.id) }
                    var sessionBackfilled = false
                    val patched = existing.messages.map { lm ->
                        val rm = remoteById[normalizeID(lm.id)] ?: return@map lm
                        val nextFiles = if (lm.files.isEmpty() && rm.files.isNotEmpty()) rm.files else lm.files
                        val nextImages = if (lm.images.isEmpty() && rm.images.isNotEmpty()) rm.images else lm.images
                        if (nextFiles !== lm.files || nextImages !== lm.images) {
                            sessionBackfilled = true
                            lm.copy(files = nextFiles, images = nextImages)
                        } else {
                            lm
                        }
                    }
                    if (sessionBackfilled) {
                        sessionsByKey[key] = existing.copy(messages = patched)
                        changed = true
                    }
                    if (rs.updatedAt == localUpdated && rs.messages.size == existing.messages.size) {
                        dirtySessions.remove(key)
                    }
                }
            }
        }

        // Clean up any local sessions pointing to groups deleted remotely.
        val cleanedSessions = sessionsByKey.values.map { s ->
            val gid = s.groupID
            if (gid != null && normalizeID(gid) !in validGroupKeys) {
                changed = true
                s.copy(groupID = null)
            } else {
                s
            }
        }.sortedByDescending { it.updated }

        val cutoff = remote.serverTime - TOMBSTONE_RETENTION_MS
        val nextMeta = LocalChatSyncMeta(
            accountKey = meta.accountKey,
            lastSyncedAt = maxOf(meta.lastSyncedAt, remote.serverTime),
            deletedSessions = deletedSessions.filterValues { it >= cutoff },
            deletedGroups = deletedGroups.filterValues { it >= cutoff },
            groupUpdatedAt = groupUpdatedAt.filterKeys { it in validGroupKeys },
            dirtySessionIDs = dirtySessions,
            dirtyGroupIDs = dirtyGroups,
            fileSyncVersion = meta.fileSyncVersion,
            pendingFileRefs = meta.pendingFileRefs,
        )

        return MergeResult(
            groups = groupsByKey.values.toList(),
            sessions = cleanedSessions,
            meta = nextMeta,
            changed = changed,
            materializedFiles = materializedAny,
            pendingFileRefs = pendingFileRefs,
        )
    }
}

package dev.miao.app

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.miao.core.AccountEnrollment
import dev.miao.core.AccountEnrollmentApproval
import dev.miao.core.AccountEnrollmentRequest
import dev.miao.core.AccountEnrollmentStore
import dev.miao.core.AccountRosterException
import dev.miao.core.AcceptedAccountEnrollment
import dev.miao.core.CanonicalJson
import dev.miao.core.ClientScenePhase
import dev.miao.core.DeviceIdentity
import dev.miao.core.HostRegistry
import dev.miao.core.HubAccount
import dev.miao.core.HubAccountException
import dev.miao.core.HubChatGroupSync
import dev.miao.core.HubChatSessionSync
import dev.miao.core.HubChatSyncResult
import dev.miao.core.HubConnection
import dev.miao.core.HubDirectoryHost
import dev.miao.core.MiaoWalletSnapshot
import dev.miao.core.PairingInvitation
import dev.miao.core.RemoteConnectionState
import dev.miao.core.RemoteRPCException
import java.io.File
import java.util.UUID
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Same shape as the iOS AppModel: one signed-in Hub identity, many authorized computers. */
class AppModel(private val context: Context) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val preferences = context.getSharedPreferences("miao", Context.MODE_PRIVATE)
    private val identity = DeviceIdentity(KeystoreIdentityStorage(context))
    private val directory = File(context.filesDir, "remote")
    private val sceneID = UUID.randomUUID()

    var hosts by mutableStateOf<List<dev.miao.core.AuthorizedHost>>(emptyList())
        private set
    var attempts by mutableStateOf<List<dev.miao.core.PairingAttempt>>(emptyList())
        private set
    var error by mutableStateOf<String?>(null)
    var incomingPairLink by mutableStateOf<String?>(null)
    var incomingLocalSessionID by mutableStateOf<String?>(null)
    var incomingRemoteSession by mutableStateOf<Pair<String, String>?>(null)
    var pairing by mutableStateOf<String?>(null)
        private set
    var fingerprint by mutableStateOf<String?>(null)
        private set
    var accountURL by mutableStateOf("")
    var accountSignedIn by mutableStateOf(false)
        private set
    var accountBusy by mutableStateOf(false)
        private set
    var accountError by mutableStateOf<String?>(null)
    var walletSnapshot by mutableStateOf<MiaoWalletSnapshot?>(null)
        private set
    var walletBusy by mutableStateOf(false)
        private set
    var walletError by mutableStateOf<String?>(null)
    var discoveredHosts by mutableStateOf<List<HubDirectoryHost>>(emptyList())
    var chatSyncTrigger by mutableStateOf(0)
        private set

    val isMiaoBizAccount: Boolean
        get() = HubAccount.walletOriginForHub(account?.origin ?: accountURL) != null
    var enrollmentRequest by mutableStateOf("")
    var enrollmentIncoming by mutableStateOf("")
    var enrollmentResponse by mutableStateOf("")
    var enrollmentApproved by mutableStateOf("")
    var enrollmentPin by mutableStateOf("")
    var enrollmentSigner by mutableStateOf("")
    var enrollmentSignerConsent by mutableStateOf(false)
    var enrollmentIndependentPin by mutableStateOf(false)
    var enrollmentBusy by mutableStateOf(false)
        private set
    var enrollmentError by mutableStateOf<String?>(null)
    var enrollmentComplete by mutableStateOf(false)

    val clients = mutableStateMapOf<UUID, HostClient>()
    private var registry: HostRegistry? = null
    private var enrollmentStore: AccountEnrollmentStore? = null
    private var enrollment: AccountEnrollment? = null
    private var account: HubAccount? = null
    private var accountLoaded = false
    private var accountIdentityID: String? = null
    private var accountEpoch = 0
    private var pendingOAuthOrigin: String? = null
    private var pendingOAuthActive = false
    private var sessionSlideTask: Job? = null
    private var pairTask: Job? = null
    private var loadTask: Job? = null
    private var directoryRefreshing = false
    private var phase = ClientScenePhase.ACTIVE

    val defaultAccountURL: String
        get() = BuildConfig.HUB_ORIGIN.ifEmpty { "https://hub.mtty.dev" }

    fun hostClient(id: UUID): HostClient? = clients[id]

    private fun clientsSnapshot(): List<HostClient> = clients.values.toList()

    fun load() {
        if (loadTask != null) return
        loadTask = scope.launch {
            try {
                initialize()
            } catch (failure: Throwable) {
                error = userMessage(failure)
            } finally {
                loadTask = null
            }
        }
    }

    private suspend fun initialize() {
        val (reg, enroll) = withContext(Dispatchers.IO) {
            val key = identity.loadOrCreate()
            val r = registry ?: HostRegistry(directory, key.publicKeyEncoded)
            val e = enrollmentStore ?: AccountEnrollmentStore(directory, key.publicKeyEncoded)
            r to e
        }
        registry = reg
        enrollmentStore = enroll
        if (!accountLoaded) {
            accountLoaded = true
            restoreAccount()
        }
        reload()
        if (accountSignedIn) connectAccountDevices()
    }

    private suspend fun reload() {
        val registry = registry ?: return
        val snapshot = registry.snapshot()
        val signedInAccount = if (accountSignedIn) accountIdentityID else null
        val visible = snapshot.first.filter { it.accountID == signedInAccount && it.accountID != null } +
            snapshot.first.filter { it.accountID == null }
        for ((id, client) in clients.toMap()) {
            if (visible.none {
                    it == client.record ||
                        (it.accountID != null && it.accountID == client.record.accountID && it.host == client.record.host)
                }
            ) {
                client.close()
                clients.remove(id)
            }
        }
        hosts = visible
        attempts = snapshot.second
        for (record in visible) {
            if (clients[record.id] != null) continue
            val client = HostClient(
                record,
                identity,
                File(directory, "checkpoints"),
                File(context.cacheDir, "miao-remote-files"),
                accountFor(record.host.hubURL),
                scope,
            )
            clients[record.id] = client
            // A freshly paired host has no account identity until the directory
            // refresh adopts it, so every host gets the scene notification.
            client.scene(sceneID, phase)
        }
    }

    fun pair(uri: String, label: String) {
        if (pairTask != null) return
        val registry = registry ?: return
        val invitation = try {
            PairingInvitation.parse(uri)
        } catch (failure: Throwable) {
            error = userMessage(failure)
            return
        }
        if (!accountSignedIn) {
            error = "请先登录电脑使用的中继，再扫码配对"
            return
        }
        error = null
        fingerprint = null
        pairing = "正在连接电脑…"
        pairTask = scope.launch {
            try {
                registry.begin(invitation)
                val paired = HubConnection.pair(
                    invitation = invitation,
                    identity = identity.loadOrCreate(),
                    label = label,
                    authorize = { account?.relayAuthorization(invitation.hubURL, invitation.hostID, invitation.runtimeID) },
                    pending = { value ->
                        fingerprint = value
                        pairing = "请在电脑上核对指纹并批准"
                    },
                    persist = { host, grant -> registry.approve(host, grant, invitation.pairingID) },
                    reconcile = { throw RemoteRPCException.Disconnected() },
                )
                paired.connection.close()
                reload()
                pairing = null
                fingerprint = null
            } catch (failure: Throwable) {
                error = userMessage(failure)
                pairing = null
                runCatching { reload() }
            } finally {
                pairTask = null
            }
        }
    }

    fun cancelPairing() {
        pairTask?.cancel()
        pairTask = null
        pairing = null
        fingerprint = null
    }

    private fun accountFor(hubURL: String): HubAccount? {
        val current = account ?: return null
        if (!accountSignedIn) return null
        val left = java.net.URI(hubURL)
        val right = java.net.URI(current.origin)
        val samePort = (left.port.takeIf { it != -1 } ?: if (left.scheme == "https") 443 else 80) ==
            (right.port.takeIf { it != -1 } ?: if (right.scheme == "https") 443 else 80)
        return if (
            left.scheme?.lowercase() == right.scheme?.lowercase() &&
            left.host?.lowercase() == right.host?.lowercase() && samePort
        ) {
            current
        } else {
            null
        }
    }

    private suspend fun restoreAccount() {
        val saved = preferences.getString("hub-origin", null)
            ?: preferences.getString("hub_origin", null)?.also { legacy ->
                preferences.edit().putString("hub-origin", legacy).remove("hub_origin").apply()
            }
            ?: return
        accountURL = saved
        runCatching {
            val restored = HubAccount(saved, KeystoreCredentialStorage(context, saved))
            account = restored
            accountSignedIn = restored.restore()
            if (accountSignedIn) {
                scheduleSessionSlide(delayMs = 35_000L)
                syncMiaoWallet()
            }
        }.onFailure { accountError = "中继登录未恢复，请重新使用 GitHub 登录" }
    }

    fun signIn(origin: String, email: String, password: String) {
        if (accountBusy) return
        accountBusy = true
        accountError = null
        walletBusy = false
        accountEpoch += 1
        val generation = accountEpoch
        scope.launch {
            try {
                val trimmed = origin.trim()
                val resolved = if (trimmed.isEmpty()) defaultAccountURL else trimmed
                val next = HubAccount(resolved, KeystoreCredentialStorage(context, resolved))
                accountIdentityID = null
                accountSignedIn = false
                discoveredHosts = emptyList()
                clearEnrollment()
                pairTask?.cancel()
                clientsSnapshot().forEach { it.close() }
                clients.clear()
                account?.signOut()
                account?.close()
                if (next.restore()) next.signOut()
                next.signIn(email.trim(), password)
                if (generation != accountEpoch) {
                    next.signOut()
                    next.close()
                    return@launch
                }
                account = next
                accountURL = next.origin
                accountSignedIn = true
                preferences.edit().putString("hub-origin", next.origin).apply()
                reload()
                refreshDirectory()
                syncMiaoWallet()
            } catch (failure: Throwable) {
                if (generation == accountEpoch) {
                    accountError = accountMessage(failure)
                    runCatching { reload() }
                }
            } finally {
                if (generation == accountEpoch) accountBusy = false
            }
        }
    }

    fun signInWithPhone(origin: String, phone: String, password: String) {
        if (accountBusy) return
        accountBusy = true
        accountError = null
        walletBusy = false
        accountEpoch += 1
        val generation = accountEpoch
        scope.launch {
            try {
                val trimmed = origin.trim()
                val resolved = if (trimmed.isEmpty()) "https://hub.miao.biz" else trimmed
                val next = HubAccount(resolved, KeystoreCredentialStorage(context, resolved))
                accountIdentityID = null
                accountSignedIn = false
                walletSnapshot = null
                walletError = null
                discoveredHosts = emptyList()
                clearEnrollment()
                pairTask?.cancel()
                clientsSnapshot().forEach { it.close() }
                clients.clear()
                runCatching { account?.close() }
                next.signInWithPhone(phone.trim(), password)
                if (generation != accountEpoch) {
                    runCatching { next.close() }
                    return@launch
                }
                account = next
                accountURL = next.origin
                accountSignedIn = true
                preferences.edit().putString("hub-origin", next.origin).apply()
                reload()
                syncAccountHosts(next, generation)
                syncMiaoWallet()
            } catch (failure: Throwable) {
                if (generation == accountEpoch) {
                    accountError = accountMessage(failure)
                    runCatching { reload() }
                }
            } finally {
                if (generation == accountEpoch) accountBusy = false
            }
        }
    }

    fun syncMiaoWallet() {
        if (walletBusy) return
        val current = account
        if (!accountSignedIn || current == null) {
            walletSnapshot = null
            walletError = null
            return
        }
        if (HubAccount.walletOriginForHub(current.origin) == null) {
            walletSnapshot = null
            walletError = null
            return
        }
        walletBusy = true
        walletError = null
        val generation = accountEpoch
        scope.launch {
            try {
                val device = android.os.Build.MODEL?.takeIf { it.isNotBlank() } ?: "android"
                val snap = current.fetchMiaoWallet(device)
                if (generation == accountEpoch && accountSignedIn) {
                    walletSnapshot = snap
                    walletError = null
                }
            } catch (_: Throwable) {
                if (generation == accountEpoch) {
                    walletError = "钱包余额同步失败，请稍后重试"
                }
            } finally {
                if (generation == accountEpoch) walletBusy = false
            }
        }
    }

    fun signOut() {
        if (accountBusy) return
        accountBusy = true
        walletBusy = false
        accountEpoch += 1
        accountIdentityID = null
        accountSignedIn = false
        walletSnapshot = null
        walletError = null
        discoveredHosts = emptyList()
        scope.launch {
            try {
                clearEnrollment()
                pairTask?.cancel()
                clientsSnapshot().forEach { it.close() }
                clients.clear()
                try {
                    account?.signOut()
                    accountError = null
                } catch (_: Throwable) {
                    accountError = "已从本机退出。中继撤销未确认，请联网后再次退出登录"
                }
                runCatching { reload() }
            } finally {
                accountBusy = false
            }
        }
    }

    fun refreshDirectory() {
        if (directoryRefreshing) return
        val current = account
        if (!accountSignedIn || current == null) return
        directoryRefreshing = true
        accountError = null
        val generation = accountEpoch
        scope.launch {
            try {
                val directoryHosts = current.hosts()
                if (generation != accountEpoch || !accountSignedIn) return@launch
                discoveredHosts = directoryHosts
                registry?.let { registry ->
                    runCatching { registry.rename(directoryHosts, current.origin) }
                    reload()
                }
                admitSignedInHosts(directoryHosts, current, generation)
                if (generation != accountEpoch || !accountSignedIn) return@launch
                discoveredHosts = directoryHosts
            } catch (failure: Throwable) {
                if (generation != accountEpoch) return@launch
                accountError = accountMessage(failure)
                if (failure is HubAccountException && failure.kind == HubAccountException.Kind.AUTHENTICATION_REQUIRED) {
                    accountIdentityID = null
                    accountSignedIn = false
                    discoveredHosts = emptyList()
                    clientsSnapshot().forEach { it.close() }
                    clients.clear()
                }
            } finally {
                directoryRefreshing = false
            }
        }
    }

    /** One tap connects account computers: enrolled devices use accepted trust, fresh devices auto-admit. */
    fun connectAccountDevices() {
        if (accountBusy || enrollmentBusy || !accountSignedIn) return
        val current = account ?: return
        accountBusy = true
        accountError = null
        val generation = accountEpoch
        scope.launch {
            try {
                syncAccountHosts(current, generation)
            } catch (failure: Throwable) {
                if (generation == accountEpoch) {
                    accountError = accountMessage(failure)
                    if (failure is HubAccountException && failure.kind == HubAccountException.Kind.AUTHENTICATION_REQUIRED) {
                        accountIdentityID = null
                        accountSignedIn = false
                        discoveredHosts = emptyList()
                        clientsSnapshot().forEach { it.close() }
                        clients.clear()
                    }
                }
            } finally {
                if (generation == accountEpoch) accountBusy = false
            }
        }
    }

    private suspend fun syncAccountHosts(current: HubAccount, generation: Int) {
        val directoryHosts = current.hosts()
        if (generation != accountEpoch || !accountSignedIn) return
        discoveredHosts = directoryHosts
        val accountID = current.authenticatedAccountID()
        registry?.restoreAccountHosts(current.origin, accountID)
        runCatching { registry?.rename(directoryHosts, current.origin) }
        admitSignedInHosts(directoryHosts, current, generation)
        if (generation != accountEpoch || !accountSignedIn) return
        discoveredHosts = directoryHosts
    }

    private suspend fun admitSignedInHosts(
        directory: List<HubDirectoryHost>,
        account: HubAccount,
        epoch: Int,
    ) {
        val registry = registry ?: return
        val accountID = account.authenticatedAccountID()
        accountIdentityID = accountID
        val origin = account.origin
        val key = identity.loadOrCreate()
        registry.synchronizeAccount(origin, accountID, directory)
        for (host in directory) {
            if (!host.online || host.revokedAt != null) continue
            if (registry.isAccountHostHidden(origin, accountID, host.hostID)) continue
            if (epoch != accountEpoch || !accountSignedIn) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
            val existing = hosts.firstOrNull {
                it.host.hubURL == origin && it.host.target.hostID == host.hostID &&
                    it.host.target.runtimeID == host.runtimeID
            }
            if (existing != null && existing.accountID == accountID && !existing.expired) continue
            runCatching {
                val admitted = HubConnection.autoAdmit(
                    account = account,
                    discovered = host,
                    identity = key,
                    accountAccess = true,
                    existingID = existing?.id,
                    persist = { record, grant -> registry.admitSignedIn(record, grant, accountID) },
                    reconcile = { throw RemoteRPCException.Disconnected() },
                )
                admitted.connection.close()
            }.onFailure {
                android.util.Log.w("MiaoRemote", "autoAdmit failed for ${host.name}: ${it.javaClass.simpleName}: ${it.message}", it)
                if (epoch != accountEpoch || !accountSignedIn) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
                accountError = accountMessage(it)
            }
        }
        reload()
    }

    private fun clearEnrollment() {
        scope.launch {
            enrollment?.cancel()
            enrollment = null
        }
        enrollmentRequest = ""
        enrollmentIncoming = ""
        enrollmentResponse = ""
        enrollmentApproved = ""
        enrollmentPin = ""
        enrollmentSigner = ""
        enrollmentSignerConsent = false
        enrollmentIndependentPin = false
        enrollmentError = null
        enrollmentComplete = false
    }

    fun initializeAccountSigner() {
        if (!enrollmentSignerConsent || accountBusy || enrollmentBusy || !accountSignedIn) return
        val current = account ?: return
        val store = enrollmentStore ?: return
        enrollmentBusy = true
        enrollmentError = null
        enrollmentComplete = false
        val epoch = accountEpoch
        scope.launch {
            try {
                val key = identity.loadOrCreate()
                val id = current.authenticatedAccountID()
                val existing = current.roster()
                if (epoch != accountEpoch || !accountSignedIn) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
                val rooted = AcceptedAccountEnrollment.root(key, current.origin, id, hosts, existing)
                if (existing == null) current.publishRoster(rooted.roster)
                if (epoch != accountEpoch || !accountSignedIn) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
                store.accept(rooted)
                if (epoch != accountEpoch) return@launch
                enrollmentSigner = key.publicKeyEncoded
            } catch (failure: Throwable) {
                if (epoch == accountEpoch) {
                    enrollmentError = "初始化未完成。请先独立配对电脑，并在电脑明确选择此设备作为账号签名设备。"
                }
            } finally {
                enrollmentBusy = false
            }
        }
    }

    fun createEnrollmentRequest() {
        if (accountBusy || enrollmentBusy || !accountSignedIn) return
        val current = account ?: return
        enrollmentBusy = true
        enrollmentError = null
        enrollmentComplete = false
        val epoch = accountEpoch
        scope.launch {
            try {
                val key = identity.loadOrCreate()
                val id = current.authenticatedAccountID()
                if (epoch != accountEpoch || !accountSignedIn) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
                val flow = enrollment ?: AccountEnrollment(key).also { enrollment = it }
                val request = flow.begin(current.origin, id, "Android 设备")
                if (epoch != accountEpoch) return@launch
                enrollmentRequest = String(request, Charsets.UTF_8)
            } catch (failure: Throwable) {
                if (epoch == accountEpoch) enrollmentError = "无法生成注册码，请检查账号连接后重试。"
            } finally {
                enrollmentBusy = false
            }
        }
    }

    fun approveEnrollmentRequest() {
        if (accountBusy || enrollmentBusy || !accountSignedIn) return
        val current = account ?: return
        val store = enrollmentStore ?: return
        enrollmentBusy = true
        enrollmentError = null
        enrollmentResponse = ""
        val epoch = accountEpoch
        scope.launch {
            try {
                if (enrollmentIncoming.length > 8192) throw AccountRosterException(AccountRosterException.Reason.MALFORMED)
                val request = AccountEnrollmentRequest.decode(enrollmentIncoming.toByteArray())
                val id = current.authenticatedAccountID()
                val roster = current.roster() ?: throw AccountRosterException(AccountRosterException.Reason.UNTRUSTED_SIGNER)
                val trusted = store.refresh(roster, current.origin, id)
                if (epoch != accountEpoch || !accountSignedIn) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
                val key = identity.loadOrCreate()
                val approved = AccountEnrollmentApproval.approve(
                    identity = key,
                    request = request,
                    hubURL = current.origin,
                    current = trusted.roster,
                    authority = trusted.authority,
                    pairedHosts = trusted.hosts,
                )
                val published = current.publishRoster(approved.roster)
                if (epoch != accountEpoch || !accountSignedIn) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
                store.refresh(published, current.origin, id)
                if (epoch != accountEpoch) return@launch
                enrollmentResponse = String(CanonicalJson.encodeBytes(approved.toJson()), Charsets.UTF_8)
                enrollmentSigner = key.publicKeyEncoded
            } catch (failure: Throwable) {
                if (epoch == accountEpoch) enrollmentError = "批准未完成。请核对注册码、签名设备资格与账号后重试。"
            } finally {
                enrollmentBusy = false
            }
        }
    }

    fun receiveEnrollmentApproval() {
        val missing = buildList {
            if (!enrollmentIndependentPin) add("独立来源确认")
            if (!accountSignedIn) add("账号登录")
            if (enrollment == null) add("注册会话")
            if (enrollmentStore == null) add("本地信任存储")
            if (accountBusy || enrollmentBusy) add("其他操作进行中")
        }
        if (missing.isNotEmpty()) {
            enrollmentError = "暂不能完成注册：缺" + missing.joinToString("、")
            return
        }
        val current = account ?: return
        val store = enrollmentStore ?: return
        val flow = enrollment ?: return
        enrollmentBusy = true
        enrollmentError = null
        enrollmentComplete = false
        val epoch = accountEpoch
        scope.launch {
            try {
                if (enrollmentApproved.length > 131072) throw AccountRosterException(AccountRosterException.Reason.MALFORMED)
                val id = current.authenticatedAccountID()
                val accepted = flow.receive(enrollmentApproved.toByteArray(), enrollmentPin.trim())
                if (
                    epoch != accountEpoch || !accountSignedIn || accepted.authority.accountID != id ||
                    accepted.hubURL != current.origin
                ) {
                    throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
                }
                store.accept(accepted)
                if (epoch != accountEpoch || !accountSignedIn) return@launch
                enrollmentRequest = ""
                enrollmentApproved = ""
                refreshDirectory()
                if (epoch != accountEpoch) return@launch
                accountError?.let { enrollmentError = it } ?: run { enrollmentComplete = true }
            } catch (failure: Throwable) {
                if (epoch == accountEpoch) enrollmentError = "注册未完成。请使用已信任设备直接提供的批准结果和签名公钥。"
            } finally {
                enrollmentBusy = false
            }
        }
    }

    fun scenePhase(phase: ClientScenePhase) {
        this.phase = phase
        for (client in clientsSnapshot()) {
            scope.launch { client.scene(sceneID, phase) }
        }
        if (phase == ClientScenePhase.ACTIVE && accountSignedIn && !accountBusy) {
            scheduleSessionSlide(delayMs = 0L)
            if (hosts.isEmpty()) refreshDirectory()
            chatSyncTrigger += 1
        }
    }

    suspend fun currentAccountSyncKey(): String? {
        val current = account ?: return null
        if (!accountSignedIn) return null
        val id = accountIdentityID ?: runCatching { current.authenticatedAccountID() }.getOrNull()?.also {
            accountIdentityID = it
        } ?: return null
        return "${current.origin.lowercase()}|$id"
    }

    suspend fun syncChatHistory(
        since: Long,
        groups: List<HubChatGroupSync>,
        sessions: List<HubChatSessionSync>,
    ): HubChatSyncResult? {
        val current = account ?: return null
        if (!accountSignedIn) return null
        return current.syncChatHistory(since = since, groups = groups, sessions = sessions)
    }

    suspend fun existingChatFiles(hashes: List<String>): Set<String> {
        val current = account ?: return emptySet()
        if (!accountSignedIn) return emptySet()
        return current.existingChatFiles(hashes)
    }

    suspend fun uploadChatFile(sha256: String, name: String, mimeType: String, data: ByteArray): Boolean {
        val current = account ?: return false
        if (!accountSignedIn) return false
        return current.uploadChatFile(sha256 = sha256, name = name, mimeType = mimeType, data = data)
    }

    suspend fun downloadChatFile(sha256: String): ByteArray? {
        val current = account ?: return null
        if (!accountSignedIn) return null
        return current.downloadChatFile(sha256)
    }

    /** Proactively slide mhub's 30-day session forward daily when active (matching iOS). */
    private fun scheduleSessionSlide(delayMs: Long) {
        val current = account ?: return
        val generation = accountEpoch
        sessionSlideTask?.cancel()
        sessionSlideTask = scope.launch {
            if (delayMs > 0L) kotlinx.coroutines.delay(delayMs)
            if (generation != accountEpoch || !accountSignedIn) return@launch
            try {
                current.bearer()
            } catch (failure: HubAccountException) {
                if (generation == accountEpoch && failure.kind == HubAccountException.Kind.AUTHENTICATION_REQUIRED) {
                    accountIdentityID = null
                    accountSignedIn = false
                    discoveredHosts = emptyList()
                    clientsSnapshot().forEach { it.close() }
                    clients.clear()
                    accountError = accountMessage(failure)
                }
            } catch (_: Throwable) {
                // Transient network error while sliding: keep stored credentials intact.
            }
        }
    }

    suspend fun revokeAccountHost(hostID: String): String? {
        val current = account ?: return "尚未登录远程控制账号"
        if (!accountSignedIn) return "尚未登录远程控制账号"
        return try {
            current.revokeHost(hostID)
            val matching = hosts.filter { it.host.target.hostID == hostID }
            val accountID = runCatching { current.authenticatedAccountID() }.getOrNull()
            for (record in matching) {
                registry?.forget(record.id, accountID)
                clients.remove(record.id)?.let { client ->
                    client.close()
                    client.store.clear()
                }
            }
            discoveredHosts = discoveredHosts.filterNot { it.hostID == hostID }
            reload()
            null
        } catch (failure: Throwable) {
            accountMessage(failure)
        }
    }

    fun forget(id: UUID) {
        scope.launch {
            try {
                val client = clients[id]
                val accountID = if (account != null && client != null && account?.origin == client.record.host.hubURL) {
                    runCatching { account?.authenticatedAccountID() }.getOrNull()
                } else {
                    null
                }
                registry?.forget(id, accountID)
                client?.close()
                client?.store?.clear()
                clients.remove(id)
                reload()
            } catch (failure: Throwable) {
                error = userMessage(failure)
            }
        }
    }

    fun pairingBusy(): Boolean = pairing != null

    fun remoteStateFor(id: UUID): RemoteConnectionState =
        clients[id]?.state ?: RemoteConnectionState.QUIESCENT

    private fun accountMessage(error: Throwable): String = when (error) {
        is HubAccountException -> when (error.kind) {
            HubAccountException.Kind.INVALID_ENDPOINT -> "中继地址无效，默认使用 mhub ($defaultAccountURL)"
            HubAccountException.Kind.AUTHENTICATION_REQUIRED -> "登录已失效，请重新使用 GitHub 登录"
            HubAccountException.Kind.INVALID_CREDENTIALS -> "登录未成功，请重试 GitHub 登录或核对账号信息"
            HubAccountException.Kind.REJECTED -> if (error.status == 404) {
                "这个中继不支持此功能，请更新 App 或核对中继地址"
            } else {
                "登录未成功，请重试 GitHub 登录"
            }
            HubAccountException.Kind.STORAGE -> "设备凭证暂时不可用，请解锁后重试"
            else -> "暂时无法连接 mhub，请检查网络后重试"
        }
        is dev.miao.core.AuthorizationBlockedException ->
            "账号远控接入被拒绝，请确认电脑与中继支持账号接入，且两端登录的是同一账号"
        is dev.miao.core.ProtocolIncompatibleException -> "请更新电脑和 App 后重试账号远控"
        else -> "暂时无法连接中继，请检查网络后重试"
    }

    var collapsedComputers by mutableStateOf(loadCollapsedSet("collapsed_computers"))
        private set
    var collapsedLocalGroups by mutableStateOf(loadCollapsedSet("collapsed_local_groups"))
        private set

    private fun loadCollapsedSet(key: String): Set<String> =
        preferences.getStringSet(key, emptySet())?.toSet() ?: emptySet()

    fun toggleComputerCollapsed(hostID: String) {
        val next = if (collapsedComputers.contains(hostID)) collapsedComputers - hostID else collapsedComputers + hostID
        collapsedComputers = next
        preferences.edit().putStringSet("collapsed_computers", next).apply()
    }

    fun toggleLocalGroupCollapsed(groupID: String) {
        val next = if (collapsedLocalGroups.contains(groupID)) collapsedLocalGroups - groupID else collapsedLocalGroups + groupID
        collapsedLocalGroups = next
        preferences.edit().putStringSet("collapsed_local_groups", next).apply()
    }

    fun startOAuthSignIn(origin: String = "", provider: String = "github", onUrlReady: (String) -> Unit) {
        if (accountBusy) return
        val target = origin.trim().ifEmpty { defaultAccountURL }
        accountURL = target
        pendingOAuthOrigin = target
        pendingOAuthActive = true
        preferences.edit().putString("hub-origin", target).apply()
        accountBusy = true
        accountError = null
        scope.launch {
            try {
                val hub = HubAccount(target, KeystoreCredentialStorage(context, target))
                val url = hub.oauthAuthorizeURL(provider, "miao://auth")
                pendingOAuthOrigin = hub.origin
                accountURL = hub.origin
                preferences.edit().putString("hub-origin", hub.origin).apply()
                accountBusy = false
                onUrlReady(url)
            } catch (failure: Throwable) {
                pendingOAuthActive = false
                accountBusy = false
                accountError = accountMessage(failure)
            }
        }
    }

    fun completeOAuthSignIn(code: String) {
        val trimmedCode = code.trim()
        if (trimmedCode.isEmpty()) return
        pendingOAuthActive = false
        walletBusy = false
        accountEpoch += 1
        val generation = accountEpoch
        accountBusy = true
        accountError = null
        scope.launch {
            try {
                if (registry == null) initialize()
                val target = (
                    pendingOAuthOrigin
                        ?: accountURL.trim().ifEmpty { preferences.getString("hub-origin", null) }
                        ?: defaultAccountURL
                    ).ifBlank { defaultAccountURL }
                val next = HubAccount(target, KeystoreCredentialStorage(context, target))
                accountIdentityID = null
                accountSignedIn = false
                discoveredHosts = emptyList()
                clearEnrollment()
                pairTask?.cancel()
                clientsSnapshot().forEach { it.close() }
                clients.clear()
                runCatching { account?.close() }
                next.signInWithOAuth(trimmedCode)
                if (generation != accountEpoch) {
                    runCatching { next.close() }
                    return@launch
                }
                account = next
                accountURL = next.origin
                pendingOAuthOrigin = null
                accountSignedIn = true
                preferences.edit().putString("hub-origin", next.origin).apply()
                reload()
                syncAccountHosts(next, generation)
                syncMiaoWallet()
            } catch (failure: Throwable) {
                if (generation == accountEpoch) {
                    accountError = accountMessage(failure)
                    runCatching { reload() }
                }
            } finally {
                if (generation == accountEpoch) accountBusy = false
            }
        }
    }

    fun failOAuthSignIn(reason: String) {
        // Ignore stale callback errors from browser tab restores when already signed in or idle.
        if (accountSignedIn || !pendingOAuthActive) return
        pendingOAuthActive = false
        accountBusy = false
        accountError = when (reason.lowercase()) {
            "access_denied" -> "已取消 GitHub 登录"
            "registration_closed" -> "当前 mhub 暂未开放新账号注册"
            "exchange_failed" -> "GitHub 授权验证超时或被浏览器重复触发，请再点一次重试"
            else -> "GitHub 登录未完成：$reason"
        }
    }
}

import { common } from '@kit.AbilityKit';
import { http, webSocket } from '@kit.NetworkKit';
import { preferences } from '@kit.ArkData';
import { photoAccessHelper } from '@kit.MediaLibraryKit';

export interface HostSummary {
  hostID: string;
  runtimeID: string;
  label: string;
  ready: boolean;
  statusText: string;
  sessions: RemoteSessionItem[];
}

export interface RemoteSessionItem {
  id: string;
  title: string;
  projectID: string;
  isTerminal: boolean;
  pinned: boolean;
  archived: boolean;
}

export interface ChatMessageItem {
  id: string;
  role: 'user' | 'assistant' | 'tool';
  text: string;
  toolName?: string;
}

export interface BrowseFolderEntry {
  name: string;
  path: string;
  kind: string;
  childCount?: number;
}

export interface UsageWindow {
  id: string;
  label: string;
  valueText: string;
  progress: number;
  resetText: string;
  isWarning: boolean;
  isCritical: boolean;
}

export interface QuestionOptionItem {
  label: string;
  description: string;
}

export interface QuestionGroupItem {
  header: string;
  question: string;
  multiple: boolean;
  options: QuestionOptionItem[];
}

export interface PendingQuestionState {
  requestID: string;
  items: QuestionGroupItem[];
}

export interface LocalModelProfile {
  name: string;
  baseURL: string;
  apiKey: string;
  model: string;
}

export class AppStore {
  public hubOrigin: string = 'https://hub.mtty.dev';
  public signedIn: boolean = false;
  public hosts: HostSummary[] = [];
  public collapsedHosts: string[] = [];
  public activeMode: 'local' | 'remote' = 'local';
  public activeHostID: string = '';
  public activeSessionID: string = '';
  public activeSessionTitle: string = 'miao 本地助手';
  public activeIsTerminal: boolean = false;
  public activeRuntimeHint: string = '';
  public messages: ChatMessageItem[] = [];
  public draft: string = '';
  public busy: boolean = false;
  public autoAllowTools: boolean = true;
  public appearance: 'system' | 'light' | 'dark' = 'system';
  public language: 'system' | 'zh' | 'en' = 'system';
  public localProfile: LocalModelProfile = {
    name: 'OpenAI',
    baseURL: 'https://api.openai.com/v1',
    apiKey: '',
    model: 'gpt-4.1',
  };
  public mcpUrl: string = '';
  public pendingPairLink: string = '';
  public pendingQuestion: PendingQuestionState | null = null;
  public usageWindows: UsageWindow[] = [];
  public usageRawText: string = '';
  public usageLoading: boolean = false;
  public statusBanner: string = '';

  private pref: preferences.Preferences | null = null;
  private socket: webSocket.WebSocket | null = null;
  private listeners: Array<() => void> = [];

  subscribe(listener: () => void): () => void {
    this.listeners.push(listener);
    return () => {
      this.listeners = this.listeners.filter((l) => l !== listener);
    };
  }

  private emit(): void {
    for (const listener of this.listeners) {
      listener();
    }
  }

  async initialize(context: common.UIAbilityContext): Promise<void> {
    try {
      this.pref = await preferences.getPreferences(context, 'miao_prefs');
      this.hubOrigin = (await this.pref.get('hub_origin', 'https://hub.mtty.dev')) as string;
      const collapsedRaw = (await this.pref.get('collapsed_hosts', '[]')) as string;
      this.collapsedHosts = JSON.parse(collapsedRaw) as string[];
      this.localProfile = {
        name: (await this.pref.get('local_name', 'OpenAI')) as string,
        baseURL: (await this.pref.get('local_base_url', 'https://api.openai.com/v1')) as string,
        apiKey: (await this.pref.get('local_api_key', '')) as string,
        model: (await this.pref.get('local_model', 'gpt-4.1')) as string,
      };
      this.mcpUrl = (await this.pref.get('mcp_url', '')) as string;
      this.appearance = (await this.pref.get('appearance', 'system')) as 'system' | 'light' | 'dark';
      this.language = (await this.pref.get('language', 'system')) as 'system' | 'zh' | 'en';
      this.emit();
    } catch {
      // keep defaults
    }
  }

  onScenePhase(phase: 'active' | 'background'): void {
    if (phase === 'active' && this.signedIn) {
      this.refreshHosts();
    }
  }

  handlePairingLink(uri: string): void {
    this.pendingPairLink = uri;
    this.statusBanner = '检测到配对链接，请确认电脑指纹后完成配对';
    this.emit();
  }

  async completeOAuthSignIn(code: string): Promise<void> {
    const req = http.createHttp();
    try {
      const resp = await req.request(`${this.hubOrigin}/api/auth/exchange`, {
        method: http.RequestMethod.POST,
        header: { 'Content-Type': 'application/json', 'Accept': 'application/json' },
        extraData: JSON.stringify({ code, client: 'harmonyos' }),
      });
      if (resp.responseCode >= 200 && resp.responseCode < 300) {
        this.signedIn = true;
        this.statusBanner = 'GitHub 账户已登录';
        this.emit();
        await this.refreshHosts();
      }
    } finally {
      req.destroy();
    }
  }

  async refreshHosts(): Promise<void> {
    this.emit();
  }

  async toggleHostCollapsed(hostID: string): Promise<void> {
    if (this.collapsedHosts.includes(hostID)) {
      this.collapsedHosts = this.collapsedHosts.filter((id) => id !== hostID);
    } else {
      this.collapsedHosts = [...this.collapsedHosts, hostID];
    }
    if (this.pref) {
      await this.pref.put('collapsed_hosts', JSON.stringify(this.collapsedHosts));
      await this.pref.flush();
    }
    this.emit();
  }

  async saveLocalProfile(profile: LocalModelProfile): Promise<void> {
    this.localProfile = profile;
    if (this.pref) {
      await this.pref.put('local_name', profile.name);
      await this.pref.put('local_base_url', profile.baseURL);
      await this.pref.put('local_api_key', profile.apiKey);
      await this.pref.put('local_model', profile.model);
      await this.pref.flush();
    }
    this.emit();
  }

  async saveAppearance(mode: 'system' | 'light' | 'dark'): Promise<void> {
    this.appearance = mode;
    if (this.pref) {
      await this.pref.put('appearance', mode);
      await this.pref.flush();
    }
    this.emit();
  }

  async pickMediaAttachments(): Promise<string[]> {
    try {
      const picker = new photoAccessHelper.PhotoViewPicker();
      const result = await picker.select({
        MIMEType: photoAccessHelper.PhotoViewMIMETypes.IMAGE_VIDEO_TYPE,
        maxSelectNumber: 5,
      });
      return result.photoUris ?? [];
    } catch {
      return [];
    }
  }

  selectRemoteSession(host: HostSummary, session: RemoteSessionItem): void {
    this.activeMode = 'remote';
    this.activeHostID = host.hostID;
    this.activeSessionID = session.id;
    this.activeSessionTitle = session.title;
    this.activeIsTerminal = session.isTerminal;
    this.activeRuntimeHint = session.isTerminal ? '当前在 mtty 终端内，输入命令或 agy / codex / miao 启动 AI' : '';
    this.emit();
  }

  switchToLocal(): void {
    this.activeMode = 'local';
    this.activeSessionTitle = 'miao 本地助手';
    this.activeIsTerminal = false;
    this.activeRuntimeHint = '';
    this.emit();
  }

  async sendMessage(text: string): Promise<void> {
    const clean = text.trim();
    if (!clean) return;
    this.messages = [...this.messages, { id: `${Date.now()}-u`, role: 'user', text: clean }];
    this.draft = '';
    this.busy = true;
    this.emit();

    if (this.activeMode === 'local') {
      await this.sendLocalOpenAI(clean);
    } else {
      this.busy = false;
      this.emit();
    }
  }

  private async sendLocalOpenAI(prompt: string): Promise<void> {
    if (!this.localProfile.apiKey || !this.localProfile.baseURL) {
      this.messages = [
        ...this.messages,
        { id: `${Date.now()}-a`, role: 'assistant', text: '请先在「设置 → 本地模型」配置 Base URL 与 API Key。' },
      ];
      this.busy = false;
      this.emit();
      return;
    }
    const req = http.createHttp();
    try {
      const endpoint = `${this.localProfile.baseURL.replace(/\/+$/, '')}/chat/completions`;
      const resp = await req.request(endpoint, {
        method: http.RequestMethod.POST,
        header: {
          'Content-Type': 'application/json',
          'Authorization': `Bearer ${this.localProfile.apiKey}`,
        },
        extraData: JSON.stringify({
          model: this.localProfile.model,
          messages: this.messages.map((m) => ({
            role: m.role === 'tool' ? 'assistant' : m.role,
            content: m.text,
          })),
        }),
      });
      const parsed = JSON.parse(String(resp.result)) as Record<string, Object>;
      const choices = (parsed['choices'] as Array<Record<string, Object>>) ?? [];
      const first = choices[0];
      const msgObj = first ? (first['message'] as Record<string, Object>) : undefined;
      const reply = msgObj && typeof msgObj['content'] === 'string' ? (msgObj['content'] as string) : `请求完成 (${prompt.length} chars)`;
      this.messages = [...this.messages, { id: `${Date.now()}-a`, role: 'assistant', text: reply }];
    } catch (err) {
      this.messages = [
        ...this.messages,
        { id: `${Date.now()}-e`, role: 'assistant', text: `请求失败：${String(err)}` },
      ];
    } finally {
      req.destroy();
      this.busy = false;
      this.emit();
    }
  }

  stopGeneration(): void {
    this.busy = false;
    this.socket?.close();
    this.emit();
  }
}

export const appStore = new AppStore();

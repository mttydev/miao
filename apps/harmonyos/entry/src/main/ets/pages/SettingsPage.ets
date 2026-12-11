import { router } from '@kit.ArkUI';
import { appStore } from '../state/AppStore';

@Entry
@Component
struct SettingsPage {
  @State private hubOrigin: string = appStore.hubOrigin;
  @State private localName: string = appStore.localProfile.name;
  @State private localBaseUrl: string = appStore.localProfile.baseURL;
  @State private localApiKey: string = appStore.localProfile.apiKey;
  @State private localModel: string = appStore.localProfile.model;
  @State private mcpUrl: string = appStore.mcpUrl;
  @State private autoAllowTools: boolean = appStore.autoAllowTools;
  @State private appearance: 'system' | 'light' | 'dark' = appStore.appearance;
  @State private showGuide: boolean = false;

  build() {
    Column() {
      Row() {
        Text('设置').fontSize(20).fontWeight(FontWeight.Bold)
        Blank()
        Button('完成')
          .type(ButtonType.Capsule)
          .backgroundColor('#007AFF')
          .fontColor('#FFFFFF')
          .height(32)
          .onClick(async () => {
            appStore.hubOrigin = this.hubOrigin.trim() || 'https://hub.mtty.dev';
            appStore.autoAllowTools = this.autoAllowTools;
            appStore.mcpUrl = this.mcpUrl.trim();
            await appStore.saveLocalProfile({
              name: this.localName.trim() || 'Custom',
              baseURL: this.localBaseUrl.trim(),
              apiKey: this.localApiKey.trim(),
              model: this.localModel.trim(),
            });
            await appStore.saveAppearance(this.appearance);
            router.back();
          })
      }
      .width('100%')
      .padding({ left: 16, right: 16, top: 14, bottom: 10 })

      Scroll() {
        Column({ space: 14 }) {
          // Hub Account & Relay card
          Column({ space: 8 }) {
            Text('远程账户与中继').fontSize(14).fontWeight(FontWeight.Bold)
            Text('与电脑端 mtty 登录同一 GitHub 账号即可自动发现电脑，消息全程端到端加密。').fontSize(12).fontColor('#666666')
            TextInput({ placeholder: 'https://hub.mtty.dev', text: this.hubOrigin }).onChange((v) => { this.hubOrigin = v; })
          }.padding(14).backgroundColor('#FFFFFF').borderRadius(12).width('100%').alignItems(HorizontalAlign.Start)

          // Card-based Local Model Config
          Column({ space: 8 }) {
            Text('本地模型配置（OpenAI 兼容）').fontSize(14).fontWeight(FontWeight.Bold)
            Row({ space: 8 }) {
              Button('OpenAI').type(ButtonType.Normal).height(28).fontSize(12).onClick(() => {
                this.localName = 'OpenAI'; this.localBaseUrl = 'https://api.openai.com/v1'; this.localModel = 'gpt-4.1';
              })
              Button('DeepSeek').type(ButtonType.Normal).height(28).fontSize(12).onClick(() => {
                this.localName = 'DeepSeek'; this.localBaseUrl = 'https://api.deepseek.com/v1'; this.localModel = 'deepseek-chat';
              })
              Button('mtok').type(ButtonType.Normal).height(28).fontSize(12).onClick(() => {
                this.localName = 'mtok'; this.localBaseUrl = 'https://my.mtty.dev/v1'; this.localModel = 'claude-sonnet-4';
              })
            }
            TextInput({ placeholder: '配置名称', text: this.localName }).onChange((v) => { this.localName = v; })
            TextInput({ placeholder: 'Base URL', text: this.localBaseUrl }).onChange((v) => { this.localBaseUrl = v; })
            TextInput({ placeholder: 'API Key', text: this.localApiKey }).type(InputType.Password).onChange((v) => { this.localApiKey = v; })
            TextInput({ placeholder: '模型名称', text: this.localModel }).onChange((v) => { this.localModel = v; })
            Row() {
              Text('默认允许本地工具（联网搜索与文件读写）').fontSize(13)
              Blank()
              Toggle({ type: ToggleType.Switch, isOn: this.autoAllowTools }).onChange((v) => { this.autoAllowTools = v; })
            }.width('100%')
            TextInput({ placeholder: 'MCP 服务器地址（可选）', text: this.mcpUrl }).onChange((v) => { this.mcpUrl = v; })
          }.padding(14).backgroundColor('#FFFFFF').borderRadius(12).width('100%').alignItems(HorizontalAlign.Start)

          // Appearance
          Column({ space: 8 }) {
            Text('外观模式').fontSize(14).fontWeight(FontWeight.Bold)
            Row({ space: 8 }) {
              Button('跟随系统').type(ButtonType.Capsule).backgroundColor(this.appearance === 'system' ? '#007AFF' : '#E5E5EA').fontColor(this.appearance === 'system' ? '#FFFFFF' : '#111111').onClick(() => { this.appearance = 'system'; })
              Button('浅色').type(ButtonType.Capsule).backgroundColor(this.appearance === 'light' ? '#007AFF' : '#E5E5EA').fontColor(this.appearance === 'light' ? '#FFFFFF' : '#111111').onClick(() => { this.appearance = 'light'; })
              Button('深色').type(ButtonType.Capsule).backgroundColor(this.appearance === 'dark' ? '#007AFF' : '#E5E5EA').fontColor(this.appearance === 'dark' ? '#FFFFFF' : '#111111').onClick(() => { this.appearance = 'dark'; })
            }
          }.padding(14).backgroundColor('#FFFFFF').borderRadius(12).width('100%').alignItems(HorizontalAlign.Start)

          // Built-in User Guide
          Column({ space: 8 }) {
            Row() {
              Text('使用指南').fontSize(14).fontWeight(FontWeight.Bold)
              Blank()
              Text(this.showGuide ? '收起' : '展开').fontSize(12).fontColor('#007AFF').onClick(() => { this.showGuide = !this.showGuide; })
            }.width('100%')
            if (this.showGuide) {
              Text('1. 登录与电脑端 mtty 相同的 GitHub 账号或扫码配对即可远程控制终端标签页。\n2. 键入「/」呼出按字母排序的斜杠命令补全，/usage 查看原生限额进度条。\n3. 支持选择照片和视频，局域网直传并自动回退至加密中继。\n4. 任意消息双击即可自由划词选字或一键复制。')
                .fontSize(12)
                .fontColor('#444444')
                .lineHeight(20)
            }
          }.padding(14).backgroundColor('#FFFFFF').borderRadius(12).width('100%').alignItems(HorizontalAlign.Start)
        }.padding(16)
      }.layoutWeight(1)
    }
    .width('100%')
    .height('100%')
    .backgroundColor('#F2F2F7')
  }
}

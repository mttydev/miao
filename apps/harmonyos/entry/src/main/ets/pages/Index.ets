import { router } from '@kit.ArkUI';
import { appStore, ChatMessageItem, HostSummary, RemoteSessionItem } from '../state/AppStore';
import { MiaoCatMark } from '../components/MiaoCatMark';
import { MarkdownMessage } from '../components/MarkdownMessage';
import { InteractiveQuestionSheet } from '../components/InteractiveQuestionSheet';
import { UsageInspectionDialog } from '../components/UsageInspectionDialog';

@Entry
@Component
struct Index {
  @State private showSidebar: boolean = false;
  @State private tick: number = 0;
  @State private draft: string = '';
  @State private attachedUris: string[] = [];
  @State private showUsagePopup: boolean = false;
  private unsubscribe: () => void = () => {};

  aboutToAppear(): void {
    this.unsubscribe = appStore.subscribe(() => {
      this.tick += 1;
    });
  }

  aboutToDisappear(): void {
    this.unsubscribe();
  }

  private slashMatches(): string[] {
    const trimmed = this.draft.trimStart();
    if (!trimmed.startsWith('/') || trimmed.includes(' ')) return [];
    const all = ['/agent', '/diff', '/model', '/usage'];
    return all.filter((cmd) => cmd.startsWith(trimmed.toLowerCase()));
  }

  build() {
    Stack() {
      SideBarContainer(SideBarContainerType.Overlay) {
        // Sidebar Drawer
        Column({ space: 10 }) {
          Row() {
            Row({ space: 8 }) {
              MiaoCatMark({ markSize: 28 })
              Text('miao').fontSize(18).fontWeight(FontWeight.Bold)
            }
            Blank()
            Text('设置').fontSize(13).fontColor('#007AFF').onClick(() => {
              this.showSidebar = false;
              router.pushUrl({ url: 'pages/SettingsPage' });
            })
          }
          .width('100%')
          .padding({ bottom: 8 })

          Divider()

          Button('+ 新建本地对话')
            .type(ButtonType.Capsule)
            .backgroundColor('#F2F2F7')
            .fontColor('#111111')
            .width('100%')
            .onClick(() => {
              appStore.switchToLocal();
              this.showSidebar = false;
            })

          Text('远程电脑').fontSize(12).fontColor('#666666').width('100%').padding({ top: 6 })
          if (appStore.hosts.length === 0) {
            Text('前往「设置」登录 GitHub 或扫码配对电脑端 mtty。').fontSize(12).fontColor('#888888')
          } else {
            ForEach(appStore.hosts, (host: HostSummary) => {
              Column({ space: 4 }) {
                Row() {
                  Text(`${appStore.collapsedHosts.includes(host.hostID) ? '▸' : '▾'} ${host.label}`)
                    .fontSize(14)
                    .fontWeight(FontWeight.Medium)
                  Blank()
                  Text(host.statusText).fontSize(11).fontColor(host.ready ? '#007AFF' : '#888888')
                }
                .width('100%')
                .padding(8)
                .borderRadius(8)
                .backgroundColor('#F4F4F5')
                .onClick(() => appStore.toggleHostCollapsed(host.hostID))

                if (!appStore.collapsedHosts.includes(host.hostID)) {
                  ForEach(host.sessions, (session: RemoteSessionItem) => {
                    Text(`${session.isTerminal ? '⌘' : '💬'} ${session.title}`)
                      .fontSize(13)
                      .padding({ left: 16, top: 6, bottom: 6 })
                      .width('100%')
                      .onClick(() => {
                        appStore.selectRemoteSession(host, session);
                        this.showSidebar = false;
                      })
                  })
                }
              }.width('100%')
            })
          }
        }
        .padding(16)
        .width('100%')
        .height('100%')
        .backgroundColor('#FFFFFF')

        // Main Chat Content
        Column() {
          // Top bar
          Row({ space: 10 }) {
            Text('☰').fontSize(20).padding(6).onClick(() => { this.showSidebar = !this.showSidebar; })
            Column({ space: 2 }) {
              Text(appStore.activeSessionTitle).fontSize(16).fontWeight(FontWeight.SemiBold).maxLines(1)
              if (appStore.activeRuntimeHint.length > 0) {
                Text(appStore.activeRuntimeHint).fontSize(11).fontColor('#007AFF').maxLines(1)
              }
            }.alignItems(HorizontalAlign.Start).layoutWeight(1)
            Text('用量').fontSize(13).fontColor('#007AFF').onClick(() => { this.showUsagePopup = true; })
            Text('设置').fontSize(13).fontColor('#007AFF').onClick(() => { router.pushUrl({ url: 'pages/SettingsPage' }); })
          }
          .width('100%')
          .padding({ left: 12, right: 14, top: 10, bottom: 10 })
          .backgroundColor('#FFFFFF')

          Divider()

          // Message list
          if (appStore.messages.length === 0) {
            Column({ space: 12 }) {
              MiaoCatMark({ markSize: 56 })
              Text('有什么可以帮你？').fontSize(18).fontWeight(FontWeight.SemiBold)
              Text('支持手机端本地对话与远程控制电脑 mtty 终端标签页').fontSize(13).fontColor('#666666')
            }
            .justifyContent(FlexAlign.Center)
            .layoutWeight(1)
            .width('100%')
          } else {
            List({ space: 10 }) {
              ForEach(appStore.messages, (msg: ChatMessageItem) => {
                ListItem() {
                  Row() {
                    if (msg.role === 'user') Blank()
                    Column() {
                      MarkdownMessage({ content: msg.text })
                    }
                    .padding(12)
                    .borderRadius(14)
                    .backgroundColor(msg.role === 'user' ? '#E8F2FF' : '#F6F6F7')
                    .constraintSize({ maxWidth: '88%' })
                  }.width('100%')
                }
              })
            }
            .padding(12)
            .layoutWeight(1)
            .width('100%')
          }

          // Alphabetical slash-command autocomplete bar
          if (this.slashMatches().length > 0) {
            Row({ space: 8 }) {
              ForEach(this.slashMatches(), (cmd: string) => {
                Button(cmd)
                  .type(ButtonType.Capsule)
                  .height(28)
                  .fontSize(12)
                  .backgroundColor('#F2F2F7')
                  .fontColor('#111111')
                  .onClick(() => {
                    if (cmd === '/usage') {
                      this.draft = '';
                      this.showUsagePopup = true;
                    } else {
                      this.draft = `${cmd} `;
                    }
                  })
              })
            }
            .width('100%')
            .padding({ left: 12, right: 12, bottom: 6 })
          }

          // ChatGPT-style composer
          Column({ space: 8 }) {
            if (this.attachedUris.length > 0) {
              Row() {
                Text(`已选择 ${this.attachedUris.length} 个媒体文件`).fontSize(12).fontColor('#007AFF')
                Blank()
                Text('清空').fontSize(12).fontColor('#666666').onClick(() => { this.attachedUris = []; })
              }.width('100%')
            }
            TextInput({ placeholder: '输入消息，或键入 / 呼出斜杠命令…', text: this.draft })
              .borderRadius(18)
              .onChange((val) => { this.draft = val; })
            Row({ space: 8 }) {
              Button('+ 媒体')
                .type(ButtonType.Capsule)
                .height(32)
                .fontSize(12)
                .backgroundColor('#EFEFF4')
                .fontColor('#111111')
                .onClick(async () => {
                  const picked = await appStore.pickMediaAttachments();
                  this.attachedUris = [...this.attachedUris, ...picked];
                })
              Blank()
              if (appStore.busy) {
                Button('停止')
                  .type(ButtonType.Capsule)
                  .height(32)
                  .fontSize(12)
                  .backgroundColor('#007AFF')
                  .fontColor('#FFFFFF')
                  .onClick(() => appStore.stopGeneration())
              } else {
                Button('发送')
                  .type(ButtonType.Capsule)
                  .height(32)
                  .fontSize(12)
                  .backgroundColor('#007AFF')
                  .fontColor('#FFFFFF')
                  .onClick(async () => {
                    const text = this.draft.trim();
                    if (text === '/usage') {
                      this.draft = '';
                      this.showUsagePopup = true;
                      return;
                    }
                    this.draft = '';
                    this.attachedUris = [];
                    await appStore.sendMessage(text);
                  })
              }
            }.width('100%')
          }
          .padding(12)
          .backgroundColor('#FFFFFF')
        }
        .width('100%')
        .height('100%')
        .backgroundColor('#FAFAFB')
      }
      .showSideBar(this.showSidebar)
      .showControlButton(false)
      .sideBarWidth(300)
      .onChange((visible: boolean) => { this.showSidebar = visible; })

      if (appStore.pendingQuestion !== null) {
        Column() {
          InteractiveQuestionSheet({
            question: appStore.pendingQuestion,
            onSubmit: () => { appStore.pendingQuestion = null; this.tick += 1; },
            onCancel: () => { appStore.pendingQuestion = null; this.tick += 1; },
          })
        }
        .width('100%')
        .height('100%')
        .backgroundColor('#66000000')
        .justifyContent(FlexAlign.Center)
      }

      if (this.showUsagePopup) {
        Column() {
          UsageInspectionDialog({
            windows: appStore.usageWindows,
            rawText: appStore.usageRawText,
            loading: appStore.usageLoading,
            onRefresh: () => { this.tick += 1; },
            onClose: () => { this.showUsagePopup = false; },
          })
        }
        .width('100%')
        .height('100%')
        .backgroundColor('#66000000')
        .justifyContent(FlexAlign.Center)
      }
    }
    .width('100%')
    .height('100%')
  }
}

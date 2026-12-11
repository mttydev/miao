import { BrowseFolderEntry } from '../state/AppStore';

@Component
export struct FolderPickerDialog {
  @Prop currentPath: string = '';
  @Prop entries: BrowseFolderEntry[] = [];
  @State private showHidden: boolean = true;
  onEnter: (path: string) => void = () => {};
  onUp: () => void = () => {};
  onCreateTerminal: (path: string) => void = () => {};
  onClose: () => void = () => {};

  build() {
    Column({ space: 10 }) {
      Text('选择电脑目录并新建终端').fontSize(17).fontWeight(FontWeight.Bold)
      Text(this.currentPath.length > 0 ? this.currentPath : '根目录').fontSize(12).fontColor('#666666')
      Row() {
        Button('↑ 返回上级').type(ButtonType.Normal).backgroundColor('#EFEFF4').fontColor('#111111').onClick(() => this.onUp())
        Blank()
        Row({ space: 4 }) {
          Checkbox().select(this.showHidden).onChange((v) => { this.showHidden = v; })
          Text('显示隐藏目录').fontSize(12)
        }
      }.width('100%')

      List({ space: 6 }) {
        ForEach(
          this.entries.filter((e: BrowseFolderEntry) => this.showHidden || !e.name.startsWith('.')),
          (entry: BrowseFolderEntry) => {
            ListItem() {
              Row() {
                Column({ space: 2 }) {
                  Text(`${entry.kind === 'drive' ? '💽' : '📁'} ${entry.name}`).fontSize(14).fontWeight(FontWeight.Medium)
                  if (entry.childCount !== undefined) {
                    Text(`${entry.childCount} 个子项`).fontSize(11).fontColor('#666666')
                  }
                }.alignItems(HorizontalAlign.Start)
                Blank()
                Text('›').fontSize(16).fontColor('#888888')
              }
              .width('100%')
              .padding(10)
              .borderRadius(8)
              .backgroundColor('#F6F6F7')
              .onClick(() => this.onEnter(entry.path))
            }
          },
        )
      }
      .height(260)
      .width('100%')

      Row({ space: 10 }) {
        Button('取消').type(ButtonType.Normal).backgroundColor('#E5E5EA').fontColor('#111111').onClick(() => this.onClose())
        Blank()
        Button('在此目录新建终端')
          .type(ButtonType.Capsule)
          .backgroundColor('#007AFF')
          .fontColor('#FFFFFF')
          .onClick(() => this.onCreateTerminal(this.currentPath))
      }.width('100%')
    }
    .padding(16)
    .backgroundColor('#FFFFFF')
    .borderRadius(16)
    .width('92%')
  }
}

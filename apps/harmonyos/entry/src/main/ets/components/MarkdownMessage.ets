import { pasteboard } from '@kit.BasicServicesKit';

@Component
export struct MarkdownMessage {
  @Prop content: string = '';
  @State private inlineSelectable: boolean = false;
  @State private copied: boolean = false;

  private copyAll(): void {
    const data = pasteboard.createData(pasteboard.MIMETYPE_TEXT_PLAIN, this.content);
    pasteboard.getSystemPasteboard().setData(data);
    this.copied = true;
  }

  build() {
    Column({ space: 6 }) {
      if (this.inlineSelectable) {
        Row() {
          Text('已开启自由选字（双击退出）').fontSize(11).fontColor('#007AFF')
          Blank()
          Text('完成').fontSize(11).fontColor('#007AFF').fontWeight(FontWeight.Medium).onClick(() => {
            this.inlineSelectable = false;
          })
        }
        .width('100%')
      }

      Text(this.content)
        .fontSize(15)
        .lineHeight(22)
        .copyOption(this.inlineSelectable ? CopyOptions.LocalDevice : CopyOptions.None)
        .gesture(
          TapGesture({ count: 2 }).onAction(() => {
            this.inlineSelectable = !this.inlineSelectable;
          }),
        )

      Row({ space: 14 }) {
        Text(this.copied ? '已复制' : '复制')
          .fontSize(11)
          .fontColor('#666666')
          .onClick(() => this.copyAll())
        Text('自由选字')
          .fontSize(11)
          .fontColor('#666666')
          .onClick(() => {
            this.inlineSelectable = !this.inlineSelectable;
          })
      }
    }
    .alignItems(HorizontalAlign.Start)
    .width('100%')
  }
}

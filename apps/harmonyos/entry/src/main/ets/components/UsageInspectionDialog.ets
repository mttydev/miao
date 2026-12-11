import { pasteboard } from '@kit.BasicServicesKit';
import { UsageWindow } from '../state/AppStore';

@Component
export struct UsageInspectionDialog {
  @Prop title: string = '智能体使用限额';
  @Prop windows: UsageWindow[] = [];
  @Prop rawText: string = '';
  @Prop loading: boolean = false;
  @State private showRaw: boolean = false;
  onRefresh: () => void = () => {};
  onClose: () => void = () => {};

  build() {
    Column({ space: 12 }) {
      Row() {
        Text(this.title).fontSize(17).fontWeight(FontWeight.Bold)
        Blank()
        Text('刷新').fontSize(13).fontColor('#007AFF').onClick(() => this.onRefresh())
      }.width('100%')

      if (this.loading) {
        Text('正在查询 /usage…').fontSize(14).fontColor('#666666').padding(16)
      } else {
        ForEach(this.windows, (w: UsageWindow) => {
          Column({ space: 6 }) {
            Row() {
              Text(w.label).fontSize(14).fontWeight(FontWeight.Medium)
              Blank()
              Text(w.valueText)
                .fontSize(13)
                .fontWeight(FontWeight.Bold)
                .fontColor(w.isCritical ? '#D93025' : w.isWarning ? '#E37400' : '#007AFF')
            }.width('100%')
            Progress({ value: Math.round(w.progress * 100), total: 100, type: ProgressType.Linear })
              .color(w.isCritical ? '#D93025' : w.isWarning ? '#E37400' : '#007AFF')
              .width('100%')
            if (w.resetText.length > 0) {
              Text(`重置：${w.resetText}`).fontSize(11).fontColor('#666666')
            }
          }
          .padding(10)
          .borderRadius(10)
          .backgroundColor('#F6F6F7')
          .width('100%')
          .alignItems(HorizontalAlign.Start)
        })

        if (this.rawText.length > 0) {
          Row({ space: 14 }) {
            Text(this.showRaw ? '收起原始输出' : '查看原始输出').fontSize(12).fontColor('#007AFF').onClick(() => {
              this.showRaw = !this.showRaw;
            })
            Text('复制原始文本').fontSize(12).fontColor('#007AFF').onClick(() => {
              const data = pasteboard.createData(pasteboard.MIMETYPE_TEXT_PLAIN, this.rawText);
              pasteboard.getSystemPasteboard().setData(data);
            })
          }.width('100%')
          if (this.showRaw) {
            Text(this.rawText).fontSize(11).backgroundColor('#F2F2F7').padding(8).borderRadius(8).width('100%')
          }
        }
      }

      Row() {
        Blank()
        Button('完成').type(ButtonType.Capsule).backgroundColor('#007AFF').fontColor('#FFFFFF').onClick(() => this.onClose())
      }.width('100%')
    }
    .padding(16)
    .backgroundColor('#FFFFFF')
    .borderRadius(16)
    .width('92%')
  }
}

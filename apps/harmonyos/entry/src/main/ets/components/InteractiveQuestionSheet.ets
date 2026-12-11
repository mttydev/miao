import { PendingQuestionState } from '../state/AppStore';

@Component
export struct InteractiveQuestionSheet {
  @Prop question: PendingQuestionState = { requestID: '', items: [] };
  onSubmit: (answers: string[][]) => void = () => {};
  onCancel: () => void = () => {};
  @State private selectedLabels: string[] = [];
  @State private useCustom: boolean = false;
  @State private customText: string = '';

  private toggleLabel(label: string, multiple: boolean): void {
    if (multiple) {
      if (this.selectedLabels.includes(label)) {
        this.selectedLabels = this.selectedLabels.filter((x) => x !== label);
      } else {
        this.selectedLabels = [...this.selectedLabels, label];
      }
    } else {
      this.selectedLabels = [label];
      this.useCustom = false;
    }
  }

  build() {
    Column({ space: 12 }) {
      Text(this.question.items[0]?.header || '需要你的确认').fontSize(17).fontWeight(FontWeight.Bold)
      ForEach(this.question.items, (item: { header: string; question: string; multiple: boolean; options: Array<{ label: string; description: string }> }) => {
        Column({ space: 8 }) {
          Text(item.question).fontSize(14).fontWeight(FontWeight.Medium)
          ForEach(item.options, (opt: { label: string; description: string }) => {
            Row({ space: 10 }) {
              Checkbox()
                .select(this.selectedLabels.includes(opt.label))
                .onChange(() => this.toggleLabel(opt.label, item.multiple))
              Column({ space: 2 }) {
                Text(opt.label).fontSize(14).fontWeight(FontWeight.Medium)
                if (opt.description.length > 0) {
                  Text(opt.description).fontSize(12).fontColor('#666666')
                }
              }.alignItems(HorizontalAlign.Start)
            }
            .width('100%')
            .padding(10)
            .borderRadius(10)
            .backgroundColor(this.selectedLabels.includes(opt.label) ? '#1A007AFF' : '#F4F4F5')
            .onClick(() => this.toggleLabel(opt.label, item.multiple))
          })

          Row({ space: 10 }) {
            Checkbox().select(this.useCustom).onChange((checked) => {
              this.useCustom = checked;
            })
            Text('自定义回答').fontSize(14)
          }
          if (this.useCustom) {
            TextInput({ placeholder: '输入你的回答…', text: this.customText })
              .onChange((val) => {
                this.customText = val;
              })
          }
        }.alignItems(HorizontalAlign.Start)
      })

      Row({ space: 10 }) {
        Button('取消').type(ButtonType.Normal).backgroundColor('#E5E5EA').fontColor('#111111').onClick(() => this.onCancel())
        Blank()
        Button('提交回答')
          .type(ButtonType.Capsule)
          .backgroundColor('#007AFF')
          .fontColor('#FFFFFF')
          .onClick(() => {
            const finalAns = [...this.selectedLabels];
            if (this.useCustom && this.customText.trim().length > 0) {
              finalAns.push(this.customText.trim());
            }
            this.onSubmit([finalAns]);
          })
      }.width('100%')
    }
    .padding(16)
    .backgroundColor('#FFFFFF')
    .borderRadius(16)
    .width('92%')
  }
}

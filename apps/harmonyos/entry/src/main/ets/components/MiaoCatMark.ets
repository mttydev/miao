@Component
export struct MiaoCatMark {
  @Prop markSize: number = 32;
  @State private glanceOffset: number = -2;

  aboutToAppear(): void {
    animateTo(
      { duration: 2200, iterations: -1, playMode: PlayMode.Alternate, curve: Curve.EaseInOut },
      () => {
        this.glanceOffset = 2;
      },
    );
  }

  build() {
    Stack() {
      Image($r('app.media.cat_ear_l')).width(this.markSize).height(this.markSize).objectFit(ImageFit.Contain)
      Image($r('app.media.cat_ear_r')).width(this.markSize).height(this.markSize).objectFit(ImageFit.Contain)
      Image($r('app.media.cat_head')).width(this.markSize).height(this.markSize).objectFit(ImageFit.Contain)
      Image($r('app.media.cat_hat')).width(this.markSize).height(this.markSize).objectFit(ImageFit.Contain)
      Image($r('app.media.cat_smile')).width(this.markSize).height(this.markSize).objectFit(ImageFit.Contain)
      Row({ space: this.markSize * 0.14 }) {
        Circle({ width: this.markSize * 0.08, height: this.markSize * 0.08 }).fill('#131317')
        Circle({ width: this.markSize * 0.08, height: this.markSize * 0.08 }).fill('#131317')
      }
      .offset({ x: this.glanceOffset, y: this.markSize * 0.05 })
    }
    .width(this.markSize)
    .height(this.markSize)
  }
}

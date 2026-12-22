package {
    import flash.display.Bitmap;
    import flash.display.BitmapData;
    import flash.display.Shape;
    import flash.display.Sprite;

    public class Test extends Sprite {
        public function Test() {
            var container:Sprite = new Sprite();
            var content:Sprite = new Sprite();
            container.addChild(content);
            var clip:Shape = new Shape();
            clip.graphics.beginFill(0);
            clip.graphics.drawRect(2, 0, 512, 4);
            clip.graphics.endFill();
            container.addChild(clip);
            content.mask = clip;

            var tile:BitmapData = new BitmapData(1, 4, false, 0xff0000);
            for (var i:int = 0; i < 516; i++) {
                var child:Bitmap = new Bitmap(tile);
                child.x = i;
                content.addChild(child);
            }
            var last:Bitmap = new Bitmap(new BitmapData(1, 4, false, 0x00ff00));
            last.x = 516;
            container.addChild(last);

            var result:BitmapData = new BitmapData(517, 4, false, 0);
            result.draw(container);
            for each (var x:int in [1, 2, 510, 513, 514, 516]) {
                trace(x, result.getPixel(x, 2).toString(16));
            }
        }
    }
}

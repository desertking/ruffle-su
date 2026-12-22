package {
    import flash.display.Bitmap;
    import flash.display.BitmapData;
    import flash.display.Shape;
    import flash.display.Sprite;

    public class Test extends Sprite {
        public function Test() {
            var container:Sprite = new Sprite();
            var x:int = 0;
            for each (var color:uint in [0xff0000, 0x00ff00, 0x0000ff]) {
                var tile:Bitmap = new Bitmap(new BitmapData(8, 8, false, color));
                tile.x = x;
                container.addChild(tile);
                x += 8;
            }

            var shape:Shape = new Shape();
            shape.graphics.beginFill(0xffff00);
            shape.graphics.drawRect(20, 0, 8, 8);
            shape.graphics.endFill();
            container.addChild(shape);
            var last:Bitmap = new Bitmap(new BitmapData(8, 8, false, 0xff00ff));
            last.x = 28;
            container.addChild(last);

            var result:BitmapData = new BitmapData(36, 8);
            result.draw(container);
            for each (x in [4, 12, 18, 24, 32]) {
                trace(x, result.getPixel(x, 4).toString(16));
            }
        }
    }
}

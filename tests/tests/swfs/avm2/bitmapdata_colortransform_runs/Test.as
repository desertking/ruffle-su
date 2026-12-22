package {
    import flash.display.BitmapData;
    import flash.display.Sprite;
    import flash.geom.ColorTransform;
    import flash.geom.Rectangle;

    public class Test extends Sprite {
        public function Test() {
            for each (var transparent:Boolean in [true, false]) {
                var image:BitmapData = new BitmapData(5, 2, transparent, 0);
                image.fillRect(new Rectangle(2, 0, 3, 1), 0xff102030);
                image.fillRect(new Rectangle(0, 1, 2, 1), 0xff102030);
                image.fillRect(new Rectangle(2, 1, 2, 1), 0x80ff0000);
                image.colorTransform(new Rectangle(1, 0, 3, 2),
                    new ColorTransform(1, 1, 0, 1, 16, 0, 0, 0));
                for (var y:int = 0; y < image.height; y++) {
                    var row:Array = [];
                    for (var x:int = 0; x < image.width; x++) {
                        row.push(image.getPixel32(x, y).toString(16));
                    }
                    trace(row.join(" "));
                }
            }
        }
    }
}

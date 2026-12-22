package {
    import flash.display.Bitmap;
    import flash.display.BitmapData;
    import flash.display.Sprite;

    public class Test extends Sprite {
        public function Test() {
            var container:Sprite = new Sprite();
            var red:BitmapData = new BitmapData(1, 1, false, 0xff0000);
            for (var i:int = 0; i < 513; i++) {
                var tile:Bitmap = new Bitmap(red);
                tile.x = i;
                container.addChild(tile);
            }
            var result:BitmapData = new BitmapData(514, 1, false, 0);
            result.draw(container);
            for each (var x:int in [0, 511, 512, 513]) {
                trace(x, result.getPixel(x, 0).toString(16));
            }
        }
    }
}

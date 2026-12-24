package {
    import flash.display.Bitmap;
    import flash.display.BitmapData;
    import flash.display.Sprite;
    import flash.filters.ColorMatrixFilter;
    import flash.geom.Matrix;
    import flash.geom.Point;
    import flash.geom.Rectangle;

    public class Test extends Sprite {
        private const COLORS:Array = [0xFFFF0000, 0xFF00FF00, 0xFF0000FF, 0xFFFFFF00];

        private function gpuDirty(bd:BitmapData):void {
            bd.applyFilter(bd, bd.rect, new Point(0, 0), new ColorMatrixFilter([1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0]));
        }

        private function dump(name:String, bd:BitmapData, y:int):void {
            for (var i:int = 0; i < COLORS.length; i++) {
                trace(name + " " + i + " " + bd.getPixel32(i * 80 + 40, y).toString(16));
            }
        }

        public function Test() {
            var target:BitmapData = new BitmapData(320, 240, true, 0xFF808080);
            gpuDirty(target);
            var i:int;

            var sprite:BitmapData = new BitmapData(64, 48, true, 0);
            for (i = 0; i < COLORS.length; i++) {
                sprite.fillRect(sprite.rect, COLORS[i]);
                target.copyPixels(sprite, sprite.rect, new Point(i * 80 + 8, 8), null, null, true);
            }

            var filled:BitmapData = new BitmapData(64, 48, true, 0);
            var shape:Sprite = new Sprite();
            shape.graphics.beginBitmapFill(filled, null, false, false);
            shape.graphics.drawRect(0, 0, 64, 48);
            shape.graphics.endFill();
            var scratch:BitmapData = new BitmapData(320, 240, true, 0);
            gpuDirty(scratch);
            for (i = 0; i < COLORS.length; i++) {
                filled.fillRect(filled.rect, COLORS[3 - i]);
                scratch.copyPixels(filled, filled.rect, new Point(0, 0), null, null, true);
                target.draw(shape, new Matrix(1, 0, 0, 1, i * 80 + 8, 64));
            }

            var other:BitmapData = new BitmapData(320, 240, true, 0xFF000000);
            gpuDirty(other);
            var chained:BitmapData = new BitmapData(64, 48, true, 0);
            for (i = 0; i < COLORS.length; i++) {
                chained.fillRect(chained.rect, COLORS[i]);
                other.copyPixels(chained, chained.rect, new Point(i * 80 + 8, 8), null, null, true);
                target.copyPixels(other, new Rectangle(i * 80 + 8, 8, 64, 48), new Point(i * 80 + 8, 120), null, null, true);
                other.setPixel32(i * 80 + 40, 20, 0xFFFFFFFF);
            }

            var large:BitmapData = new BitmapData(1024, 1024, true, 0);
            for (i = 0; i < COLORS.length * 2; i++) {
                large.fillRect(large.rect, COLORS[i % 4]);
                target.copyPixels(large, new Rectangle(0, 0, 64, 48), new Point((i % 4) * 80 + 8, 184), null, null, true);
            }

            addChild(new Bitmap(target.clone()));
            dump("copy", target, 32);
            dump("fill", target, 88);
            dump("chained", target, 144);
            dump("large", target, 200);
            dump("other", other, 20);
        }
    }
}

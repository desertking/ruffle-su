package {
    import flash.display.Bitmap;
    import flash.display.BitmapData;
    import flash.display.Sprite;
    import flash.filters.BlurFilter;
    import flash.filters.ColorMatrixFilter;
    import flash.geom.Point;
    import flash.geom.Rectangle;

    public class Test extends Sprite {
        private function gpuDirty(bd:BitmapData):void {
            bd.applyFilter(bd, bd.rect, new Point(0, 0), new ColorMatrixFilter([1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0]));
        }

        private function pattern(w:int, h:int, transparent:Boolean, seed:uint):BitmapData {
            var bd:BitmapData = new BitmapData(w, h, transparent, 0);
            for (var y:int = 0; y < h; y += 8) {
                for (var x:int = 0; x < w; x += 8) {
                    var a:uint = transparent ? ((x * 7 + y * 3 + seed) % 256) : 255;
                    bd.fillRect(new Rectangle(x, y, 8, 8), (a << 24) | (((x * 5 + seed) % 256) << 16) | (((y * 9) % 256) << 8) | ((seed * 13) % 256));
                }
            }
            return bd;
        }

        private function dump(name:String, bd:BitmapData, points:Array):void {
            for each (var p:Array in points) {
                var c:uint = bd.getPixel32(p[0], p[1]);
                trace(name + " " + p[0] + "," + p[1]);
                trace(c >>> 24);
                trace((c >> 16) & 255);
                trace((c >> 8) & 255);
                trace(c & 255);
            }
        }

        public function Test() {
            var target:BitmapData = pattern(320, 240, true, 1);
            gpuDirty(target);
            var source:BitmapData = pattern(160, 120, true, 2);
            gpuDirty(source);
            var opaque:BitmapData = pattern(96, 64, false, 3);
            gpuDirty(opaque);
            var cpu:BitmapData = pattern(64, 64, true, 4);

            target.copyPixels(source, new Rectangle(10, 10, 100, 80), new Point(20, 30));
            target.copyPixels(opaque, new Rectangle(0, 0, 96, 64), new Point(200, 20));
            target.copyPixels(cpu, new Rectangle(8, 8, 48, 48), new Point(150, 150));
            target.copyPixels(source, new Rectangle(0, 0, 160, 120), new Point(260, 200));
            target.copyPixels(source, new Rectangle(40, 40, 60, 60), new Point(-30, -20));
            target.copyPixels(source, new Rectangle(0, 0, 50, 50), new Point(100, 180), null, null, true);
            target.applyFilter(target, new Rectangle(0, 0, 40, 40), new Point(280, 0), new BlurFilter(4, 4, 1));

            var opaqueTarget:BitmapData = pattern(128, 96, false, 5);
            gpuDirty(opaqueTarget);
            opaqueTarget.copyPixels(opaque, new Rectangle(16, 8, 64, 48), new Point(30, 20));
            opaqueTarget.copyPixels(source, new Rectangle(0, 0, 64, 64), new Point(70, 40));

            dump("target", target, [[20, 30], [119, 109], [60, 60], [200, 20], [295, 83], [150, 150], [197, 197], [260, 200], [319, 239], [0, 0], [29, 39], [100, 180], [149, 229], [290, 10], [5, 230]]);
            dump("opaque", opaqueTarget, [[30, 20], [93, 67], [70, 40], [127, 95], [0, 0]]);

            var a:Bitmap = new Bitmap(target);
            addChild(a);
            var b:Bitmap = new Bitmap(opaqueTarget);
            b.x = 190;
            b.y = 140;
            addChild(b);
        }
    }
}

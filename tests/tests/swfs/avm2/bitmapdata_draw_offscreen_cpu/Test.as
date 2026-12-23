package {
    import flash.display.Bitmap;
    import flash.display.BitmapData;
    import flash.display.DisplayObject;
    import flash.display.Shape;
    import flash.display.Sprite;
    import flash.filters.BitmapFilter;
    import flash.filters.BlurFilter;
    import flash.filters.DropShadowFilter;
    import flash.filters.GlowFilter;
    import flash.geom.ColorTransform;
    import flash.geom.Matrix;
    import flash.geom.Point;
    import flash.geom.Rectangle;

    public class Test extends Sprite {
        private var slot:int = 0;
        private var tiles:BitmapData = pattern();

        public function Test() {
            run("bitmap", image(false), new Matrix(1.31, 0.42, -0.37, 1.13, 14.3, 3.7), null, null);
            run("smooth", image(true), new Matrix(1.31, 0.42, -0.37, 1.13, 14.3, 3.7), new ColorTransform(0.5, 1, 1, 0.8, 40, 0, -20, 0), null);
            run("clip", image(true), new Matrix(1.6, 0, 0, 1.4, 3.3, 4.6), null, new Rectangle(8.5, 10.25, 30, 24.5));
            run("masked", masked(), null, null, null);
            run("nested_mask", nested(), null, null, new Rectangle(4, 4, 44, 40));
            filtered("glow", new GlowFilter(0xFF8000, 0.75, 6, 6, 2, 2));
            filtered("shadow", new DropShadowFilter(4, 45, 0x203040, 0.8, 4, 4, 1, 1));
            filtered("blur", new BlurFilter(5, 3, 1));
        }

        private function pattern():BitmapData {
            var bmd:BitmapData = new BitmapData(30, 26, true, 0);
            for (var y:int = 0; y < 26; y++) {
                for (var x:int = 0; x < 30; x++) {
                    var a:uint = (int(x / 5) + int(y / 4)) % 4 == 3 ? 0x50 : 0xFF;
                    bmd.setPixel32(x, y, (a << 24) | ((x * 8) << 16) | ((y * 9) << 8) | ((x * y) & 0xFF));
                }
            }
            return bmd;
        }

        private function image(smoothing:Boolean):Sprite {
            var s:Sprite = new Sprite();
            s.addChild(new Bitmap(tiles, "never", smoothing));
            return s;
        }

        private function circle(x:Number, y:Number, r:Number, color:uint, alpha:Number):Shape {
            var s:Shape = new Shape();
            s.graphics.beginFill(color, alpha);
            s.graphics.drawCircle(x, y, r);
            s.graphics.endFill();
            return s;
        }

        private function masked():Sprite {
            var s:Sprite = new Sprite();
            var content:Sprite = image(false);
            content.x = 6.3;
            content.y = 9.2;
            content.scaleX = content.scaleY = 1.37;
            var mask:Shape = circle(28.4, 24.2, 17.3, 0, 0.2);
            s.addChild(circle(30, 30, 24, 0x3060C0, 0.6));
            s.addChild(content);
            s.addChild(mask);
            content.mask = mask;
            return s;
        }

        private function nested():Sprite {
            var s:Sprite = new Sprite();
            var inner:Sprite = masked();
            var mask:Shape = circle(18, 30, 21, 0, 1);
            s.addChild(inner);
            s.addChild(mask);
            inner.mask = mask;
            s.addChild(circle(44, 40, 8, 0xE02010, 1));
            return s;
        }

        private function report(name:String, bmd:BitmapData):void {
            trace(name + " bounds " + bmd.getColorBoundsRect(0xFF000000, 0, false));
            var points:Array = [[5, 6], [11, 12], [20, 15], [31, 26], [15, 29], [22, 40], [30, 30], [40, 22], [44, 41], [52, 12]];
            for each (var p:Array in points) {
                var c:uint = bmd.getPixel32(p[0], p[1]);
                trace(name + " " + p[0] + "," + p[1]);
                trace(c >>> 24);
                trace((c >> 16) & 0xFF);
                trace((c >> 8) & 0xFF);
                trace(c & 0xFF);
            }
        }

        private function show(bmd:BitmapData):void {
            var bitmap:Bitmap = new Bitmap(bmd);
            bitmap.x = (slot % 4) * 64 + 2;
            bitmap.y = int(slot / 4) * 64 + 2;
            addChild(bitmap);
            slot++;
        }

        private function run(name:String, source:DisplayObject, m:Matrix, ct:ColorTransform, clip:Rectangle):void {
            var bmd:BitmapData = new BitmapData(60, 60, true, 0);
            bmd.draw(source, m, ct, null, clip, true);
            report(name, bmd);
            show(bmd);
        }

        private function filtered(name:String, filter:BitmapFilter):void {
            var source:BitmapData = new BitmapData(60, 60, true, 0);
            source.draw(circle(25, 27, 15, 0x20C040, 1));
            source.fillRect(new Rectangle(30, 30, 16, 14), 0xFFC02060);
            var bmd:BitmapData = new BitmapData(60, 60, true, 0);
            bmd.applyFilter(source, source.rect, new Point(0, 0), filter);
            report(name, bmd);
            show(bmd);
        }
    }
}

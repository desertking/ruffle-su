package {
    import flash.display.BitmapData;
    import flash.display.Sprite;
    import flash.geom.ColorTransform;
    import flash.geom.Matrix;

    public class Test extends Sprite {
        public function Test() {
            var src:BitmapData = new BitmapData(16, 16, true, 0);
            for (var y:int = 0; y < 16; y++) {
                for (var x:int = 0; x < 16; x++) {
                    src.setPixel32(x, y, (uint(128 + x * 8) << 24) | (x * 16) << 16 | (y * 16) << 8 | 0x40);
                }
            }
            var solid:BitmapData = new BitmapData(16, 16, false, 0xC08040);
            run("multiply_identity", src, scaled(1, 16, 16), null, "multiply", false, true);
            run("multiply_clipped", src, scaled(1, -4, -7), null, "multiply", true, true);
            run("multiply_opaque_identity", solid, scaled(1, 17, 18), null, "multiply", false, false);
            run("multiply_scaled", src, scaled(2.5, 3, 4), null, "multiply", true, true);
            run("multiply_rotated", src, rotated(0.6, 2.0, 20, 4), null, "multiply", true, true);
            run("multiply_colortransform", src, scaled(2, 5, 6), new ColorTransform(1, 0.5, 1, 0.75, 10, 0, -20, 0), "multiply", false, true);
            run("multiply_opaque_target", src, rotated(-0.3, 1.7, 6, 18), null, "multiply", true, false);
            run("multiply_opaque_source", solid, scaled(2, 5, 6), null, "multiply", false, true);
            run("multiply_empty_target", src, scaled(2, 5, 6), null, "multiply", false, true, 0);
            run("screen_identity", src, scaled(1, 16, 16), null, "screen", false, true);
            run("screen_clipped", src, scaled(1, -4, -7), null, "screen", true, true);
            run("screen_opaque_identity", solid, scaled(1, 17, 18), null, "screen", false, false);
            run("screen_scaled", src, scaled(2.5, 3, 4), null, "screen", true, true);
            run("screen_rotated", src, rotated(0.6, 2.0, 20, 4), null, "screen", true, true);
            run("screen_colortransform", src, scaled(2, 5, 6), new ColorTransform(1, 0.5, 1, 0.75, 10, 0, -20, 0), "screen", false, true);
            run("screen_opaque_target", src, rotated(-0.3, 1.7, 6, 18), null, "screen", true, false);
            run("screen_opaque_source", solid, scaled(2, 5, 6), null, "screen", false, true);
            run("screen_empty_target", src, scaled(2, 5, 6), null, "screen", false, true, 0);
            run("add_identity", src, scaled(1, 16, 16), null, "add", true, true);
        }

        private function scaled(s:Number, tx:Number, ty:Number):Matrix {
            var m:Matrix = new Matrix();
            m.scale(s, s);
            m.translate(tx, ty);
            return m;
        }

        private function rotated(r:Number, s:Number, tx:Number, ty:Number):Matrix {
            var m:Matrix = new Matrix();
            m.scale(s, s);
            m.rotate(r);
            m.translate(tx, ty);
            return m;
        }

        private function run(name:String, src:BitmapData, m:Matrix, ct:ColorTransform, blend:String, smooth:Boolean, transparent:Boolean, fill:uint = 0x80204060):void {
            var dst:BitmapData = new BitmapData(48, 48, transparent, fill);
            dst.fillRect(dst.rect, fill);
            dst.draw(src, m, ct, blend, null, smooth);
            var points:Array = [[1, 1], [8, 9], [12, 20], [20, 12], [24, 24], [30, 33], [38, 10], [40, 40]];
            for each (var p:Array in points) {
                var c:uint = dst.getPixel32(p[0], p[1]);
                trace(name + " " + p[0] + "," + p[1]);
                trace(c >>> 24);
                trace((c >> 16) & 0xFF);
                trace((c >> 8) & 0xFF);
                trace(c & 0xFF);
            }
        }
    }
}

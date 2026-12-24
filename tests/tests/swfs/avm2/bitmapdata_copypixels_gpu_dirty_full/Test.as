package {
    import flash.display.BitmapData;
    import flash.display.Sprite;
    import flash.filters.ColorMatrixFilter;
    import flash.geom.Point;
    import flash.geom.Rectangle;

    public class Test extends Sprite {
        private function target(transparent:Boolean):BitmapData {
            var bd:BitmapData = new BitmapData(200, 200, transparent, 0xFF000000);
            for (var y:int = 0; y < 200; y += 20) {
                bd.fillRect(new Rectangle(0, y, 200, 20), ((55 + y) << 24) | (y << 16) | ((200 - y) << 8) | 0x40);
            }
            bd.applyFilter(bd, bd.rect, new Point(0, 0), new ColorMatrixFilter([0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0]));
            return bd;
        }

        private function run(name:String, source:BitmapData, rect:Rectangle, at:Point, merge:Boolean, transparent:Boolean):void {
            var bd:BitmapData = target(transparent);
            bd.copyPixels(source, rect, at, null, null, merge);
            var small:BitmapData = new BitmapData(10, 10, true, 0x80FF0000);
            bd.copyPixels(small, small.rect, new Point(90, 90), null, null, true);
            for each (var p:Array in [[0, 0], [199, 199], [95, 95], [50, 150], [150, 50], [100, 25]]) {
                var c:uint = bd.getPixel32(p[0], p[1]);
                trace(name + " " + p[0] + "," + p[1]);
                trace(c >>> 24);
                trace((c >> 16) & 255);
                trace((c >> 8) & 255);
                trace(c & 255);
            }
        }

        public function Test() {
            var full:Rectangle = new Rectangle(0, 0, 200, 200);
            var zero:Point = new Point(0, 0);
            for each (var transparent:Boolean in [true, false]) {
                var s:String = transparent ? "t" : "o";
                run(s + "_opaque_merge", new BitmapData(200, 200, true, 0xFF123456), full, zero, true, transparent);
                run(s + "_opaque_copy", new BitmapData(200, 200, true, 0xFF123456), full, zero, false, transparent);
                run(s + "_half_merge", new BitmapData(200, 200, true, 0x80AB3456), full, zero, true, transparent);
                run(s + "_half_copy", new BitmapData(200, 200, true, 0x80AB3456), full, zero, false, transparent);
                run(s + "_solid_merge", new BitmapData(200, 200, false, 0x654321), full, zero, true, transparent);
                var hole:BitmapData = new BitmapData(200, 200, true, 0xFF336699);
                hole.setPixel32(50, 150, 0x40336699);
                run(s + "_hole_merge", hole, full, zero, true, transparent);
                run(s + "_part_merge", new BitmapData(200, 200, true, 0xFF778899), full, new Point(1, 0), true, transparent);
                run(s + "_big_merge", new BitmapData(300, 260, true, 0xFF778899), new Rectangle(40, 30, 200, 200), zero, true, transparent);
            }
        }
    }
}

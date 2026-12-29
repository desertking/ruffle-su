package {
    import flash.display.Bitmap;
    import flash.display.BitmapData;
    import flash.display.CapsStyle;
    import flash.display.GradientType;
    import flash.display.GraphicsPathWinding;
    import flash.display.InterpolationMethod;
    import flash.display.JointStyle;
    import flash.display.Shape;
    import flash.display.SpreadMethod;
    import flash.display.Sprite;
    import flash.display.StageQuality;
    import flash.filters.BlurFilter;
    import flash.geom.ColorTransform;
    import flash.geom.Matrix;
    import flash.geom.Point;
    import flash.geom.Rectangle;

    public class Test extends Sprite {
        private var slot:int = 0;

        public function Test() {
            run("solid", solid(), translated(3.3, 2.6), null, true, 0, null);
            run("winding", winding(), translated(0.5, 0.25), null, true, 0, null);
            run("lines", lines(), translated(1.7, 1.2), null, true, 0, null);
            run("linear", linearGradients(), translated(0, 0), null, true, 0, null);
            run("radial", radialGradients(), translated(0.4, 0.4), null, true, 0, null);
            run("rotated_opaque", solid(), rotated(0.6, 0.8, 30, -8), new ColorTransform(1, 0.6, 0.8, 0.7, 20, 0, -30, 0), false, 0xFF336699, null);
            run("nested", nested(), translated(2, 2), null, true, 0x40FF0000, null);
            run("tinted_gradient", radialGradients(), rotated(-0.4, 0.9, 10, 18), new ColorTransform(0.5, 1, 1, 0.8, 0, 40, 0, -10), true, 0x2000FF00, null);
            run("low", solid(), translated(3.3, 2.6), null, true, 0, StageQuality.LOW);
            run("medium", lines(), translated(1.7, 1.2), null, true, 0, StageQuality.MEDIUM);
            twice();
            afterGpu();
        }

        private function translated(x:Number, y:Number):Matrix {
            return new Matrix(1, 0, 0, 1, x, y);
        }

        private function rotated(r:Number, s:Number, tx:Number, ty:Number):Matrix {
            var m:Matrix = new Matrix();
            m.scale(s, s * 1.1);
            m.rotate(r);
            m.translate(tx, ty);
            return m;
        }

        private function solid():Sprite {
            var s:Sprite = new Sprite();
            s.graphics.beginFill(0xE02010);
            s.graphics.drawRect(4.3, 6.7, 30.6, 20.45);
            s.graphics.endFill();
            s.graphics.beginFill(0x2060F0, 0.5);
            s.graphics.drawCircle(32.2, 30.9, 17.35);
            s.graphics.endFill();
            s.graphics.beginFill(0x10D020, 0.25);
            s.graphics.drawEllipse(8, 30, 40, 18);
            s.graphics.endFill();
            return s;
        }

        private function star(cx:Number, cy:Number, r:Number):Vector.<Number> {
            var data:Vector.<Number> = new Vector.<Number>();
            for (var i:int = 0; i < 5; i++) {
                var a:Number = -Math.PI / 2 + i * 4 * Math.PI / 5;
                data.push(cx + r * Math.cos(a), cy + r * Math.sin(a));
            }
            return data;
        }

        private function winding():Sprite {
            var s:Sprite = new Sprite();
            var commands:Vector.<int> = Vector.<int>([1, 2, 2, 2, 2]);
            s.graphics.beginFill(0xF0C000, 0.75);
            s.graphics.drawPath(commands, star(20, 22, 19), GraphicsPathWinding.EVEN_ODD);
            s.graphics.endFill();
            s.graphics.beginFill(0x8000FF, 0.6);
            s.graphics.drawPath(commands, star(38, 38, 19), GraphicsPathWinding.NON_ZERO);
            s.graphics.endFill();
            return s;
        }

        private function lines():Sprite {
            var s:Sprite = new Sprite();
            s.graphics.lineStyle(7.5, 0x1020E0, 0.6, false, "normal", CapsStyle.ROUND, JointStyle.ROUND);
            s.graphics.moveTo(4, 50);
            s.graphics.lineTo(18, 6);
            s.graphics.curveTo(36, 60, 54, 10);
            s.graphics.lineTo(26, 26);
            s.graphics.lineStyle(2.5, 0x20E040, 1, false, "normal", CapsStyle.SQUARE, JointStyle.MITER, 3);
            s.graphics.drawRect(10.5, 34.25, 30, 14);
            s.graphics.lineStyle(0, 0x000000, 1);
            s.graphics.drawCircle(30, 30, 27);
            return s;
        }

        private function linearGradients():Sprite {
            var s:Sprite = new Sprite();
            var m:Matrix = new Matrix();
            m.createGradientBox(40, 30, 0.4, 2, 2);
            s.graphics.beginGradientFill(GradientType.LINEAR, [0xFF0000, 0x00FF00, 0x0000FF], [1, 0.5, 1], [0, 128, 255], m, SpreadMethod.PAD);
            s.graphics.drawRect(1, 1, 50, 34);
            s.graphics.endFill();
            m = new Matrix();
            m.createGradientBox(12, 12, -0.7, 30, 30);
            s.graphics.beginGradientFill(GradientType.LINEAR, [0xFFFF00, 0x00FFFF], [1, 0.3], [0, 255], m, SpreadMethod.REPEAT, InterpolationMethod.LINEAR_RGB);
            s.graphics.drawRoundRect(24, 28, 34, 30, 10, 10);
            s.graphics.endFill();
            return s;
        }

        private function radialGradients():Sprite {
            var s:Sprite = new Sprite();
            var m:Matrix = new Matrix();
            m.createGradientBox(24, 24, 0, 2, 2);
            s.graphics.beginGradientFill(GradientType.RADIAL, [0xFFFFFF, 0xFF8000, 0x400080], [1, 0.8, 0.4], [0, 100, 255], m, SpreadMethod.REFLECT);
            s.graphics.drawCircle(18, 18, 17);
            s.graphics.endFill();
            m = new Matrix();
            m.createGradientBox(34, 34, 0.3, 24, 24);
            s.graphics.beginGradientFill(GradientType.RADIAL, [0xFFFFFF, 0x2080F0, 0x000000], [1, 1, 0], [0, 140, 255], m, SpreadMethod.PAD, InterpolationMethod.LINEAR_RGB, 0.6);
            s.graphics.drawCircle(41, 41, 17);
            s.graphics.endFill();
            return s;
        }

        private function nested():Sprite {
            var s:Sprite = new Sprite();
            var a:Sprite = solid();
            a.x = 10;
            a.y = -4;
            a.rotation = 20;
            a.scaleX = 0.7;
            a.alpha = 0.8;
            s.addChild(a);
            var b:Shape = new Shape();
            b.graphics.beginFill(0xFF00FF, 0.5);
            b.graphics.drawRect(0, 0, 20, 20);
            b.graphics.endFill();
            b.x = 30.4;
            b.y = 30.6;
            b.transform.colorTransform = new ColorTransform(1, 1, 0.5, 1, 0, 64, 0, 0);
            s.addChild(b);
            return s;
        }

        private function report(name:String, bmd:BitmapData):void {
            trace(name + " bounds " + bmd.getColorBoundsRect(0xFF000000, 0, false));
            var points:Array = [[4, 7], [5, 8], [20, 15], [34, 26], [33, 31], [15, 17], [22, 40], [30, 30], [40, 22], [48, 48], [10, 50], [52, 12]];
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
            bitmap.x = (slot % 6) * 64 + 2;
            bitmap.y = int(slot / 6) * 64 + 2;
            addChild(bitmap);
            slot++;
        }

        private function run(name:String, source:Sprite, m:Matrix, ct:ColorTransform, transparent:Boolean, fill:uint, quality:String):void {
            var bmd:BitmapData = new BitmapData(60, 60, transparent, fill);
            if (quality == null) {
                bmd.draw(source, m, ct, null, null, true);
            } else {
                bmd.drawWithQuality(source, m, ct, null, null, true, quality);
            }
            report(name, bmd);
            show(bmd);
        }

        private function twice():void {
            var bmd:BitmapData = new BitmapData(60, 60, true, 0);
            bmd.draw(solid(), translated(1, 1));
            bmd.setPixel32(30, 30, 0xFF00FF00);
            bmd.draw(lines(), translated(0.5, 0.5), new ColorTransform(1, 1, 1, 0.5));
            report("twice", bmd);
            show(bmd);
        }

        private function afterGpu():void {
            var bmd:BitmapData = new BitmapData(60, 60, true, 0);
            bmd.draw(solid(), translated(1, 1));
            bmd.applyFilter(bmd, bmd.rect, new Point(0, 0), new BlurFilter(2, 2, 1));
            bmd.draw(winding(), translated(0.5, 0.5));
            report("after_gpu", bmd);
            show(bmd);
        }
    }
}

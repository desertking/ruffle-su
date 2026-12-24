package {
    import flash.display.Bitmap;
    import flash.display.BitmapData;
    import flash.display.BlendMode;
    import flash.display.Shape;
    import flash.display.Sprite;
    import flash.geom.ColorTransform;

    public class Test extends Sprite {
        private var modes:Array = [
            BlendMode.NORMAL, BlendMode.LAYER, BlendMode.MULTIPLY, BlendMode.SCREEN,
            BlendMode.LIGHTEN, BlendMode.DARKEN, BlendMode.DIFFERENCE, BlendMode.ADD,
            BlendMode.SUBTRACT, BlendMode.INVERT, BlendMode.ERASE, BlendMode.OVERLAY,
            BlendMode.HARDLIGHT
        ];

        public function Test() {
            var back:Shape = new Shape();
            for (var x:int = 0; x < 28; x++) {
                back.graphics.beginFill((x * 9) << 16 | (255 - x * 9) << 8 | 0x60);
                back.graphics.drawRect(x * 20, 0, 20, 400);
                back.graphics.endFill();
            }
            addChild(back);

            for (var i:int = 0; i < modes.length; i++) {
                row(i, 0, new ColorTransform(1, 1, 1, 0));
                row(i, 1, new ColorTransform(1, 1, 1, 0, 0, 0, 0, 128));
                row(i, 2, new ColorTransform(1, 1, 1, 0.5));
                row(i, 3, new ColorTransform(1, 1, 1, 1, 0, 0, 0, -255));
            }

            masked(10, new ColorTransform(1, 1, 1, 0), BlendMode.NORMAL, null);
            masked(80, new ColorTransform(1, 1, 1, 0), BlendMode.OVERLAY, null);
            masked(150, null, BlendMode.NORMAL, new ColorTransform(1, 1, 1, 0));
            masked(220, null, BlendMode.OVERLAY, new ColorTransform(1, 1, 1, 0));
            masked(290, null, BlendMode.OVERLAY, null);
            nested(360, 0);
            nested(430, 1);
        }

        private function content(i:int):Sprite {
            var s:Sprite = new Sprite();
            s.graphics.beginFill(0x3080E0);
            s.graphics.drawRect(0, 0, 18, 30);
            s.graphics.endFill();
            var b:Bitmap = new Bitmap(new BitmapData(14, 14, true, 0xC0F0A020));
            b.x = 14;
            b.y = 8;
            s.addChild(b);
            return s;
        }

        private function row(i:int, r:int, ct:ColorTransform):void {
            var s:Sprite = content(i);
            s.x = 5 + i * 40;
            s.y = 5 + r * 40;
            s.transform.colorTransform = ct;
            s.blendMode = modes[i];
            addChild(s);
        }

        private function masked(x:int, maskCt:ColorTransform, mode:String, ct:ColorTransform):void {
            var s:Sprite = content(0);
            s.scaleX = s.scaleY = 1.6;
            s.x = x;
            s.y = 180;
            s.blendMode = mode;
            if (ct) s.transform.colorTransform = ct;
            addChild(s);
            var m:Shape = new Shape();
            m.graphics.beginFill(0xFF0000);
            m.graphics.drawCircle(25, 25, 20);
            m.graphics.endFill();
            m.x = x;
            m.y = 180;
            if (maskCt) m.transform.colorTransform = maskCt;
            addChild(m);
            s.mask = m;
        }

        private function nested(x:int, alpha:Number):void {
            var outer:Sprite = new Sprite();
            outer.blendMode = BlendMode.HARDLIGHT;
            outer.x = x;
            outer.y = 180;
            var a:Sprite = content(0);
            a.blendMode = BlendMode.ADD;
            a.alpha = alpha;
            outer.addChild(a);
            var c:Sprite = content(0);
            c.y = 35;
            c.alpha = 0;
            outer.addChild(c);
            addChild(outer);
        }
    }
}

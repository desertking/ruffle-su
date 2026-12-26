package {
    import flash.display.Bitmap;
    import flash.display.BitmapData;
    import flash.display.BlendMode;
    import flash.display.Shape;
    import flash.display.Sprite;

    public class Test extends Sprite {
        private var modes:Array = [
            BlendMode.OVERLAY, BlendMode.HARDLIGHT, BlendMode.MULTIPLY,
            BlendMode.DIFFERENCE, BlendMode.LIGHTEN, BlendMode.INVERT
        ];

        public function Test() {
            var back:Shape = new Shape();
            for (var x:int = 0; x < 28; x++) {
                back.graphics.beginFill((x * 9) << 16 | (255 - x * 9) << 8 | 0x60);
                back.graphics.drawRect(x * 20, 0, 20, 400);
                back.graphics.endFill();
            }
            addChild(back);

            tiles(this, 5, 5, 20, 20);
            tiles(this, 140, 5, 12, 12);
            tiles(this, 230, 5, 20.5, 20.5);
            alternating(this, 5, 100);
            alternating(this, 5.3, 150.7);
            masked(5, 210);
            layered(200, 210, BlendMode.LAYER);
            layered(380, 210, BlendMode.OVERLAY);
            crossing(5, 310);
        }

        private function box(parent:Sprite, x:Number, y:Number, w:Number, h:Number, color:uint, mode:String):void {
            var s:Shape = new Shape();
            s.graphics.beginFill(color);
            s.graphics.drawRect(0, 0, w, h);
            s.graphics.endFill();
            s.x = x;
            s.y = y;
            s.blendMode = mode;
            parent.addChild(s);
        }

        private function tiles(parent:Sprite, x:Number, y:Number, stepX:Number, stepY:Number):void {
            for (var i:int = 0; i < 24; i++) {
                box(parent, x + (i % 6) * stepX, y + int(i / 6) * stepY, 20, 20,
                    0x203040 + i * 0x070503, modes[i % modes.length]);
            }
        }

        private function alternating(parent:Sprite, x:Number, y:Number):void {
            for (var i:int = 0; i < 12; i++) {
                box(parent, x + i * 40, y, 30, 30, 0xC08040, modes[i % modes.length]);
                box(parent, x + i * 40 + 20, y + 10, 15, 25, 0x4060C0, BlendMode.NORMAL);
                var b:Bitmap = new Bitmap(new BitmapData(12, 12, true, 0x80F0F020));
                b.x = x + i * 40 + 28;
                b.y = y + 5;
                parent.addChild(b);
            }
        }

        private function masked(x:Number, y:Number):void {
            var s:Sprite = new Sprite();
            tiles(s, 0, 0, 20, 20);
            s.x = x;
            s.y = y;
            var m:Shape = new Shape();
            m.graphics.beginFill(0xFF0000);
            m.graphics.drawCircle(60, 40, 38);
            m.graphics.endFill();
            m.x = x;
            m.y = y;
            box(this, x - 5, y + 30, 30, 20, 0xE0A060, BlendMode.OVERLAY);
            addChild(s);
            addChild(m);
            s.mask = m;
            box(this, x + 100, y + 30, 30, 20, 0xE0A060, BlendMode.HARDLIGHT);
        }

        private function layered(x:Number, y:Number, mode:String):void {
            var s:Sprite = new Sprite();
            box(s, 0, 0, 120, 60, 0x8090A0, BlendMode.NORMAL);
            tiles(s, 10, 10, 18, 18);
            box(s, 30, 5, 20, 70, 0xFFFFFF, BlendMode.ERASE);
            box(s, 60, 20, 40, 30, 0x40C080, BlendMode.OVERLAY);
            s.x = x;
            s.y = y;
            s.blendMode = mode;
            addChild(s);
        }

        private function crossing(x:Number, y:Number):void {
            var s:Shape = new Shape();
            s.graphics.lineStyle(3, 0xFFFFFF);
            s.graphics.moveTo(0, 0);
            s.graphics.lineTo(500, 70);
            s.x = x;
            s.y = y;
            tiles(this, x, y, 60, 15);
            addChild(s);
            tiles(this, x + 20, y + 10, 60, 15);
        }
    }
}

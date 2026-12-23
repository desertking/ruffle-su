package {
    import flash.display.Bitmap;
    import flash.display.BitmapData;
    import flash.display.BlendMode;
    import flash.display.GradientType;
    import flash.display.Shape;
    import flash.display.Sprite;
    import flash.filters.BlurFilter;
    import flash.geom.ColorTransform;
    import flash.geom.Matrix;
    import flash.geom.Point;
    import flash.geom.Rectangle;

    public class Test extends Sprite {
        public function Test() {
            var big:BitmapData = new BitmapData(1600, 1200, true, 0x00000000);
            big.fillRect(new Rectangle(0, 0, 1600, 1200), 0xFF203040);
            big.applyFilter(big, new Rectangle(0, 0, 1600, 1200), new Point(0, 0), new BlurFilter(2, 2, 1));

            var star:Shape = new Shape();
            star.graphics.beginFill(0xFFCC00, 0.8);
            star.graphics.moveTo(0, -40);
            for (var i:int = 1; i <= 10; i++) {
                var r:Number = (i % 2 == 1) ? 16 : 40;
                var a:Number = i * Math.PI / 5;
                star.graphics.lineTo(Math.sin(a) * r, -Math.cos(a) * r);
            }
            star.graphics.endFill();
            star.graphics.lineStyle(3, 0x00FF80, 0.7);
            star.graphics.drawCircle(0, 0, 30);

            var gradient:Shape = new Shape();
            var gm:Matrix = new Matrix();
            gm.createGradientBox(120, 60);
            gradient.graphics.beginGradientFill(GradientType.LINEAR, [0xFF0000, 0x0000FF], [1, 0.5], [0, 255], gm);
            gradient.graphics.drawRect(0, 0, 120, 60);
            gradient.graphics.endFill();

            var stamp:BitmapData = new BitmapData(64, 48, true, 0x00000000);
            stamp.fillRect(new Rectangle(4, 4, 56, 40), 0xC080FF40);
            stamp.fillRect(new Rectangle(16, 12, 32, 24), 0xFF102030);

            var places:Array = [[60, 60], [800, 600], [1580, 1190], [5, 1180], [1590, 10], [400, 900]];
            for each (var p:Array in places) {
                var m:Matrix = new Matrix();
                m.rotate(0.3);
                m.translate(p[0], p[1]);
                big.draw(star, m, null, null, null, true);
            }
            big.draw(star, new Matrix(3, 0, 0, 3, 1200, 300), new ColorTransform(1, 0.5, 0.5, 1, 0, 40, 0, 0), BlendMode.MULTIPLY);
            big.draw(gradient, new Matrix(1, 0, 0, 1, 700, 200), null, BlendMode.ADD);
            big.draw(gradient, new Matrix(2, 0.5, -0.5, 2, 300, 400), null, null, new Rectangle(320, 420, 90, 70), true);
            big.draw(stamp, new Matrix(1, 0, 0, 1, 1000, 1000));
            big.draw(stamp, new Matrix(1.5, 0, 0, 1.5, 1560, 1170), null, null, null, true);
            big.draw(stamp, new Matrix(1, 0, 0, 1, 900, 50), null, BlendMode.SCREEN, new Rectangle(910, 60, 30, 20));
            for (var k:int = 0; k < 40; k++) {
                big.copyPixels(stamp, new Rectangle(0, 0, 2, 48), new Point(100 + k * 2, 700), null, null, true);
            }

            var points:Array = [[60, 60], [70, 50], [800, 600], [1579, 1189], [5, 1180], [1590, 10], [400, 900],
                [1200, 300], [1230, 330], [760, 230], [330, 430], [1020, 1020], [1590, 1190], [920, 70], [101, 720], [180, 720], [0, 0], [1599, 1199]];
            for each (var q:Array in points) {
                trace(q[0] + "," + q[1] + ": " + big.getPixel32(q[0], q[1]).toString(16));
            }

            var view:Bitmap = new Bitmap(big);
            view.scaleX = view.scaleY = 0.25;
            addChild(view);
        }
    }
}

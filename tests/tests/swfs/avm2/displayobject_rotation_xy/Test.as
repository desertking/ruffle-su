package {
    import flash.display.Sprite;
    import flash.geom.Matrix;

    public class Test extends Sprite {
        public function Test() {
            var s:Sprite = new Sprite();
            s.graphics.beginFill(0xFF0000);
            s.graphics.drawRect(0, 0, 100, 50);
            s.graphics.endFill();
            addChild(s);

            trace("initial: " + s.rotationX + " " + s.rotationY);

            var values:Array = [30, -45, 90, -120, 0];
            for each (var v:Number in values) {
                s.rotationY = v;
                s.rotationX = -v;
                trace("set " + v + ": rotationX=" + s.rotationX + " rotationY=" + s.rotationY);
            }

            s.rotationY = -60;
            trace("scaleX=" + s.scaleX + " scaleY=" + s.scaleY + " rotation=" + s.rotation + " x=" + s.x);

            var steps:int = 0;
            var r:Sprite = new Sprite();
            while (r.rotationY > -90 && steps < 100) {
                r.rotationY -= 10;
                steps++;
            }
            trace("tween reached " + r.rotationY + " after " + steps + " steps");

            var flip:Sprite = new Sprite();
            var original:Matrix = flip.transform.matrix;
            flip.rotationY = 180;
            flip.transform.matrix = original;
            trace("after matrix reset: rotationX=" + flip.rotationX + " rotationY=" + flip.rotationY);
        }
    }
}

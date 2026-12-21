package {
    import flash.display.Sprite;

    public class Test extends Sprite {
        public function Test() {
            var p:Point2 = new Point2(3, 4);
            trace(len2(p));
            var q:Point2 = null;
            try {
                trace(len2(q));
            } catch (e:TypeError) {
                trace("TypeError " + e.errorID);
            }
            var sum:Number = 0;
            for (var i:int = 0; i < 5; i++) {
                p.x = i;
                sum += p.x * p.y;
            }
            trace(sum);
        }

        private function len2(v:Point2):Number {
            return v.x * v.x + v.y * v.y;
        }
    }
}

class Point2 {
    public var x:Number;
    public var y:Number;

    public function Point2(x:Number, y:Number) {
        this.x = x;
        this.y = y;
    }
}

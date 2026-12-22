package {
    import flash.display.Sprite;

    public class Test extends Sprite {
        public function Test() {
            var a:Body = new Body();
            var b:Body = new Body();
            b.point.x = -3;
            trace(read(a), read(b));
            a.point = b.point;
            trace(read(a));
            a.point = null;
            check(a);
            check(null);
            trace(read(b));
        }

        private function read(body:Body):Number {
            return body.point.x;
        }

        private function check(body:Body):void {
            try {
                trace(read(body));
            } catch (e:TypeError) {
                trace(e.errorID);
            }
        }
    }
}

class Body {
    public var pad:int = 9;
    public var point:Position = new Position();
}

class Position {
    public var x:Number = 2.5;
}

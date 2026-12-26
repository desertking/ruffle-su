package {
    import flash.display.Sprite;

    public class Test extends Sprite {
        private var count:int = 0;

        public function Test() {
            trace("plain: " + plain(3));
            trace("captured: " + captured(4)());
            trace("branch: " + branch(true)() + " " + branch(false)());
            trace("inWith: " + inWith({ value: "inner" }));
            trace("inLoop: " + inLoop(5));
            trace("inTry: " + inTry());
            trace("effects: " + effects() + " " + count);
            trace("nested: " + nested()()());
        }

        private function plain(a:int):int {
            (function():void { trace("never"); });
            return a * 2;
        }

        private function captured(a:int):Function {
            (function():int { return a + 100; });
            var f:Function = function():int { return a + 1; };
            a += 10;
            (function():int { return a + 200; });
            return f;
        }

        private function branch(flag:Boolean):Function {
            flag ? function():String { return "a"; } : function():String { return "b"; };
            return flag ? function():String { return "yes"; } : function():String { return "no"; };
        }

        private function inWith(o:Object):String {
            var value:String = "outer";
            with (o) {
                (function():String { return value; });
                return value;
            }
            return "unreachable";
        }

        private function inLoop(n:int):int {
            var sum:int = 0;
            for (var i:int = 0; i < n; i++) {
                (function():void { sum = -1; });
                sum += i;
            }
            return sum;
        }

        private function inTry():String {
            try {
                (function():void { throw new Error("wrong"); });
                throw new Error("right");
            } catch (e:Error) {
                (function():void { e = null; });
                return e.message;
            }
            return "unreachable";
        }

        private function bump():int {
            return ++count;
        }

        private function effects():int {
            (function(x:int):void { count = x; });
            bump();
            (function():void { bump(); })();
            return bump();
        }

        private function nested():Function {
            var a:String = "x";
            (function():void { a = "wrong"; });
            return function():Function {
                var b:String = a + "y";
                (function():void { b = "wrong"; });
                return function():String { return b + "z"; };
            };
        }
    }
}

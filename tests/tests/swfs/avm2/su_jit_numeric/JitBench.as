package {
    import flash.display.Sprite;
    import flash.events.Event;
    import flash.utils.getTimer;
    import flash.external.ExternalInterface;

    [SWF(width="320", height="240", frameRate="60")]
    public class JitBench extends Sprite {
        private var frame:int = 0;
        private var total:Number = 0;

        public function JitBench() {
            var out:Array = [];
            for (var r:int = 0; r < 40; r++) {
                out.length = 0;
                out.push(mandel(-0.5, 0.5, 200));
                out.push(mandel(0.3, 0.1, 50));
                out.push(intOps(123456789, -987));
                out.push(intOps(2147483647, 3));
                out.push(bits(0xF0F0F0F0, 7));
                out.push(bits(-1, 31));
                out.push(mix(1e20, -3.5));
                out.push(mix(0, 0));
                out.push(uintOps(4294967295, 2));
                out.push(sumTo(1000));
                out.push(cmp(1, 2) + "," + cmp(2, 1) + "," + cmp(NaN, 1));
                out.push(fib(20));
            }
            report("check " + out.join(" "));
            addEventListener(Event.ENTER_FRAME, tick);
        }

        private function report(s:String):void {
            trace(s);
            if (ExternalInterface.available) ExternalInterface.call("jitReport", s);
        }

        private function tick(e:Event):void {
            var t0:int = getTimer();
            var acc:int = 0;
            for (var py:int = 0; py < 120; py++) {
                for (var px:int = 0; px < 160; px++) {
                    acc += mandel(-2.0 + px * 0.01875, -1.2 + py * 0.02, 60);
                }
            }
            total += getTimer() - t0;
            frame++;
            if (frame % 30 == 0) {
                report("frame " + frame + " logic_ms " + (total / 30).toFixed(2) + " acc " + acc);
                total = 0;
            }
        }

        public function mandel(cx:Number, cy:Number, maxIter:int):int {
            var x:Number = 0;
            var y:Number = 0;
            var i:int = 0;
            while (i < maxIter) {
                var x2:Number = x * x;
                var y2:Number = y * y;
                if (x2 + y2 > 4) break;
                y = 2 * x * y + cy;
                x = x2 - y2 + cx;
                i++;
            }
            return i;
        }

        public function intOps(a:int, b:int):int {
            var c:int = a * b;
            c = c + a - b;
            c++;
            var d:int = -c;
            return (c ^ d) + (c >> 3) - (d << 2);
        }

        public function bits(a:int, s:int):Number {
            return (a >>> s) + (a & 0xFF) + (a | 1) + (~a);
        }

        public function mix(a:Number, b:Number):Number {
            var r:Number = a / b;
            var t:int = int(a);
            return r + t + (a == b ? 1 : 0) + (a === a ? 2 : 0);
        }

        public function uintOps(a:uint, b:uint):uint {
            return a + b;
        }

        public function sumTo(n:int):Number {
            var s:Number = 0;
            for (var i:int = 0; i < n; i++) {
                if (i % 3 == 0) continue;
                s += i * 0.5;
            }
            return s;
        }

        public function cmp(a:Number, b:Number):int {
            if (a < b) return -1;
            if (a >= b) return 1;
            return 0;
        }

        public function fib(n:int):int {
            var a:int = 0;
            var b:int = 1;
            for (var i:int = 0; i < n; i++) {
                var t:int = a + b;
                a = b;
                b = t;
            }
            return a;
        }
    }
}

package {
    import flash.display.Sprite;

    public class Test extends Sprite {
        public function Test() {
            compareNumbers();
            compareMixed();
            nullChecks();
            localArithmetic();
            branchIntoSequence();
            throwingInsideTry();
        }

        private function cmp(a:*, b:*):String {
            var s:String = "";
            if (a < b) s += "lt "; else s += "!lt ";
            if (a <= b) s += "le "; else s += "!le ";
            if (a > b) s += "gt "; else s += "!gt ";
            if (a >= b) s += "ge "; else s += "!ge ";
            if (a == b) s += "eq "; else s += "!eq ";
            if (a === b) s += "seq"; else s += "!seq";
            if (!(a < b)) s += " nlt";
            if (!(a >= b)) s += " nge";
            return s;
        }

        private function compareNumbers():void {
            var values:Array = [0, -0, 1, -1, 1.5, NaN, Infinity, -Infinity, 2147483647, -2147483648];
            for (var i:int = 0; i < values.length; i++) {
                for (var j:int = 0; j < values.length; j++) {
                    trace(values[i] + " ? " + values[j] + ": " + cmp(values[i], values[j]));
                }
            }
            var n:Number = 0.5;
            var k:int = 0;
            var count:int = 0;
            while (n < 100) {
                n = n * 1.5 + k;
                k++;
                if (k >= 3 && n <= 50) count++;
            }
            trace("loop", n, k, count);
            var u:uint = 4000000000;
            var m:int = -1;
            trace("uint", u > m, u < m, u == 4000000000);
        }

        private function compareMixed():void {
            var vo:Object = { valueOf: function():Number { trace("valueOf a"); return 3; } };
            var vo2:Object = { valueOf: function():Number { trace("valueOf b"); return 4; } };
            trace(cmp(vo, vo2));
            trace(cmp("abc", "abd"));
            trace(cmp("10", 9));
            trace(cmp(null, undefined));
            trace(cmp(null, 0));
            trace(cmp(undefined, NaN));
            trace(cmp(true, 1));
            trace(cmp("", 0));
            trace(cmp(vo, vo));
            trace(cmp(1, 1.0));
            trace(cmp(int(5), 5.5));
        }

        private function isNull(x:*):String {
            var r:String = "";
            if (x == null) r += "null "; else r += "notnull ";
            if (x != null) r += "nn "; else r += "n ";
            if (x === null) r += "snull"; else r += "!snull";
            return r;
        }

        private function nullChecks():void {
            var values:Array = [null, undefined, 0, "", false, NaN, {}, "null"];
            for each (var v:* in values) {
                trace(v, isNull(v));
            }
            var o:Object = {child: null};
            if (o.child == null) trace("child null");
            o.child = o;
            if (o.child != null) trace("child set");
            var list:Node = new Node(1, new Node(2, new Node(3, null)));
            var sum:int = 0;
            var it:Node = list;
            while (it != null) {
                sum += it.value;
                it = it.next;
            }
            trace("sum", sum);
        }

        private function localArithmetic():void {
            var a:Number = 1.5;
            var b:Number = 2.25;
            var c:int = 2147483647;
            var d:int = 3;
            var s:String = "x";
            var u:* = undefined;
            var o:Object = { valueOf: function():Number { trace("valueOf o"); return 10; } };
            var p:Object = { valueOf: function():Number { trace("valueOf p"); return 20; } };
            trace(a * b, b * a, a + b, b - a, a - b);
            trace(c * d, c + d, d - c, d * d, c - d);
            trace(s + a, a + s, s + d);
            trace(a * u, a + u, a - u);
            trace(o * p, o + p, o - p);
            var x:Number = 0;
            for (var i:int = 0; i < 5; i++) {
                x = x * a + b;
                x = x - a * b;
            }
            trace("x", x);
            var q:int = 7;
            var r:int = q * q * q * q * q * q * q * q * q * q * q * q;
            trace("r", r);
        }

        private function branchIntoSequence():void {
            for (var i:int = 0; i < 4; i++) {
                var v:Object = (i % 2 == 0) ? null : {};
                if (((i > 1) ? v : null) == null) trace(i, "null"); else trace(i, "obj");
                var a:int = (i > 2) ? i : -i;
                if (a < (i > 1 ? 2 : 0)) trace(i, "less"); else trace(i, "notless");
            }
        }

        private function throwingInsideTry():void {
            var bad:Object = { valueOf: function():Number { throw new Error("valueOf failed"); } };
            var n:Number = 1;
            try {
                trace("before");
                if (n < bad) trace("lt"); else trace("not lt");
                trace("after");
            } catch (e:Error) {
                trace("caught", e.message);
            }
            try {
                var m:Number = n * bad;
                trace("m", m);
            } catch (e2:Error) {
                trace("caught", e2.message);
            }
            try {
                if (bad === n) trace("same"); else trace("different");
                if (bad == null) trace("is null"); else trace("not null");
            } catch (e3:Error) {
                trace("unexpected", e3.message);
            }
        }
    }
}

class Node {
    public var value:int;
    public var next:Node;
    public function Node(value:int, next:Node) {
        this.value = value;
        this.next = next;
    }
}

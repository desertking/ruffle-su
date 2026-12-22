package {
    import flash.display.Sprite;

    public class Test extends Sprite {
        public function Test() {
            var a:Body = new Body(1, 2, 0.5);
            var b:Body = new Body(-3, 4, 0.25);
            var i:int;
            var sys:Sys = new Sys();
            for (i = 0; i < 6; i++) {
                sys.add(new Body(i * 0.5, -i, 0.5 + i));
            }
            var e:Number = 0;
            for (i = 0; i < 40; i++) {
                e = sys.step(0.016);
            }
            trace("sys", e, sys.steps, sys.first.v.x, sys.first.next.v.y);
            sys.first.next.next.v = null;
            try {
                sys.step(0.016);
            } catch (err:TypeError) {
                trace("sys error", err.errorID, sys.steps);
            }
            sys.first.next.next.v = new Vec2(1, 1);
            sys.thrower = true;
            try {
                sys.step(0.016);
            } catch (err2:Error) {
                trace("sys thrown", err2.message, sys.steps);
            }
            trace("fact", sys.fact(10), sys.fact(1));
            var m:Number = 0;
            for (i = 0; i < 40; i++) {
                m = sys.mathy(i - 20.5, i * 0.25);
            }
            trace("math", m, sys.mathy(-0, 0), sys.mathy(NaN, 1), sys.same(a, a), sys.same(a, b), sys.same(null, b));
        }
    }
}

class Vec2 {
    public var x:Number;
    public var y:Number;

    public function Vec2(x:Number, y:Number) {
        this.x = x;
        this.y = y;
    }
}

class Body {
    public var v:Vec2;
    public var w:Number = 0;
    public var m_inv:Number;
    public var n:int = 7;
    public var flag:Boolean;
    public var next:Body;

    public function Body(x:Number, y:Number, m:Number) {
        v = new Vec2(x, y);
        m_inv = m;
    }

    public static function last(b:Body):Body {
        while (b.next) {
            b = b.next;
        }
        return b;
    }

    public static function depth(b:Body):int {
        var d:int = 0;
        while (b) {
            d++;
            b = b.next;
        }
        return d;
    }

    public static function pick(a:Body, b:Body):Body {
        if (a) {
            return a;
        }
        return b;
    }

    public function spin(k:int):int {
        var t:int = n * 1103515245 + 12345 + k;
        w += t * 0.000001;
        return t >> 3;
    }

    public function longLoop(count:int):Number {
        var s:Number = 0;
        for (var i:int = 0; i < count; i++) {
            s += v.x * 0.5 + (i & 7);
            n = n + 1;
        }
        return s;
    }

    public function toggle(k:int):Boolean {
        n = n ^ k;
        return !flag;
    }

    public function mixed(k:int, big:uint):uint {
        var r:uint = big - k;
        n = r;
        return r;
    }
}

class Sys {
    public var first:Body;
    public var steps:int = 0;
    public var thrower:Boolean = false;

    public function add(b:Body):void {
        b.next = first;
        first = b;
    }

    public function energy(b:Body):Number {
        return b.v.x * b.v.x + b.v.y * b.v.y;
    }

    public function check():void {
        if (thrower) {
            throw new Error("boom");
        }
    }

    public function integrate(b:Body, dt:Number):Boolean {
        b.v.x += -b.v.y * dt;
        b.v.y += b.v.x * dt;
        return b.v.x > 0;
    }

    public function step(dt:Number):Number {
        steps++;
        var total:Number = 0;
        var b:Body = first;
        while (b) {
            if (integrate(b, dt)) {
                total += energy(b);
            }
            b = b.next;
        }
        check();
        return total;
    }

    public function mathy(x:Number, y:Number):Number {
        var r:Number = Math.sqrt(Math.abs(x)) + Math.floor(x) * Math.ceil(y);
        r += Math.atan2(y, x) + Math.max(x, y) - Math.min(x, -y) + Math.round(x * 0.3);
        r += Math.sin(x) * Math.cos(y) + Math.pow(Math.abs(y), 1.5);
        return r;
    }

    public function same(a:Body, b:Body):Boolean {
        return a == b || (a != null && a === b.next);
    }

    public function fact(n:int):Number {
        if (n <= 1) {
            return 1;
        }
        return n * fact(n - 1);
    }
}

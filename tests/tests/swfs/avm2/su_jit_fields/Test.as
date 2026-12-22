package {
    import flash.display.Sprite;

    public class Test extends Sprite {
        public function Test() {
            var a:Body = new Body(1, 2, 0.5);
            var b:Body = new Body(-3, 4, 0.25);
            var j:Joint = new Joint(a, b);
            var i:int;
            for (i = 0; i < 60; i++) {
                j.apply();
            }
            trace("apply", a.v.x, a.v.y, a.w, b.v.x, b.v.y, b.w, j.acc, j.count, a.flag, b.flag);

            var chain:Body = a;
            for (i = 0; i < 5; i++) {
                var nb:Body = new Body(i, -i, 1);
                nb.next = chain;
                chain = nb;
            }
            var tail:Body = null;
            for (i = 0; i < 40; i++) {
                tail = Body.last(chain);
            }
            trace("last", tail === a, Body.depth(chain));

            var broken:Joint = new Joint(a, b);
            var errors:int = 0;
            for (i = 0; i < 40; i++) {
                broken.b = (i % 7 == 3) ? null : b;
                try {
                    broken.apply();
                } catch (e:TypeError) {
                    errors++;
                    if (errors == 1) {
                        trace("error", e.errorID);
                    }
                }
            }
            trace("broken", errors, broken.count, a.v.x, a.v.y, broken.acc);

            for (i = 0; i < 40; i++) {
                a.n = a.spin(i);
            }
            trace("spin", a.n, a.w);

            var big:Number = 0;
            for (i = 0; i < 3; i++) {
                big += a.longLoop(12000);
            }
            trace("long", big, a.n);

            var p:Body = null;
            for (i = 0; i < 40; i++) {
                p = Body.pick(i % 2 == 0 ? a : null, b);
            }
            trace("pick", p === b, Body.pick(a, b) === a);

            for (i = 0; i < 40; i++) {
                a.flag = a.toggle(i);
            }
            trace("toggle", a.flag, a.n);

            var u:uint = 0;
            for (i = 0; i < 40; i++) {
                u = a.mixed(i, 4294967295);
            }
            trace("mixed", u, a.n);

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
            var dyn:Dyn = new Dyn();
            var got:* = null;
            for (i = 0; i < 40; i++) {
                got = dyn.run(i);
            }
            trace("dyn", got, dyn.hits, dyn.tag, dyn.list.length, Dyn.counter, dyn.obj.k);
            dyn.callback = null;
            try {
                dyn.run(1);
            } catch (e3:TypeError) {
                trace("dyn null", e3.errorID, dyn.hits);
            }
            dyn.callback = function():void { throw new Error("cb"); };
            try {
                dyn.run(2);
            } catch (e4:Error) {
                trace("dyn throw", e4.message, dyn.hits);
            }
            trace("any eq", dyn.same(1, "1"), dyn.same(null, undefined), dyn.same(dyn, dyn.obj));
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

class Dyn {
    public static var counter:int = 0;
    public var hits:int = 0;
    public var tag:String = "t";
    public var list:Array = [];
    public var obj:Object = {k: 1};
    public var anything:* = 5;
    public var callback:Function;

    public function Dyn() {
        var self:Dyn = this;
        callback = function():void { self.hits++; };
    }

    public function run(i:int):* {
        callback();
        counter = counter + 1;
        Dyn.counter += 1;
        tag = "x" + i;
        list.push(i);
        obj.k = obj.k + i;
        anything = obj;
        if (anything) {
            hits = hits + 1;
        }
        var n:Number = Number(list[0]) + list.length;
        return n + obj.k;
    }

    public function same(a:*, b:*):Boolean {
        return a == b && !(a === b) || a === b;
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

class Joint {
    public var a:Body;
    public var b:Body;
    public var r1:Vec2 = new Vec2(0.5, -0.25);
    public var r2:Vec2 = new Vec2(-0.75, 0.125);
    public var n:Vec2 = new Vec2(0.6, 0.8);
    public var acc:Number = 0;
    public var count:int = 0;
    public var bias:Number = 0.01;

    public function Joint(a:Body, b:Body) {
        this.a = a;
        this.b = b;
    }

    public function apply():void {
        count++;
        var dx:Number = a.v.x + -r1.y * a.w;
        a.v.x += dx * 0.001;
        var rel:Number = b.v.x + -r2.y * b.w - (a.v.x + -r1.y * a.w);
        var rely:Number = b.v.y + r2.x * b.w - (a.v.y + r1.x * a.w);
        var vn:Number = rel * n.x + rely * n.y;
        var j:Number = (bias - vn) * 0.5;
        var old:Number = acc;
        acc = old + j;
        if (acc > 0) {
            acc = 0;
        }
        j = acc - old;
        var px:Number = n.x * j;
        var py:Number = n.y * j;
        a.v.x += -px * a.m_inv;
        a.v.y += -py * a.m_inv;
        a.w += a.m_inv * (r1.x * -py - r1.y * -px);
        b.v.x += px * b.m_inv;
        b.v.y += py * b.m_inv;
        b.w += b.m_inv * (r2.x * py - r2.y * px);
        a.flag = acc < -0.5;
        b.flag = !a.flag;
    }
}

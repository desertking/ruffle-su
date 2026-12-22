package {
    import flash.display.Sprite;

    public class Test extends Sprite {
        public function Test() {
            var a:Vec2 = new Vec2(1, 2);
            var b:Vec2 = a;
            var c:Vec2 = new Vec2(5, 6);
            var h:Holder = new Holder(a, b, c);
            var r:Number = 0;
            for (var i:int = 0; i < 40; i++) {
                r += h.mix(i);
            }
            trace("alias", r, a.x, a.y, c.x, c.y, h.flip);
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

class Holder {
    public var p:Vec2;
    public var q:Vec2;
    public var other:Vec2;
    public var flip:Boolean = false;

    public function Holder(p:Vec2, q:Vec2, other:Vec2) {
        this.p = p;
        this.q = q;
        this.other = other;
    }

    public function mix(k:int):Number {
        var before:Number = q.x;
        p.x = before + k;
        var after:Number = q.x;
        other.x = after * 0.5;
        var again:Number = p.x + other.x;
        q.y = again;
        flip = !flip;
        if (flip) {
            p = other;
        } else {
            p = q;
        }
        return before + after + again + p.y;
    }
}

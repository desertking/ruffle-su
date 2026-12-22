package
{
    import flash.display.Sprite;

    public class Test extends Sprite
    {
        public function Test()
        {
            var f:Function = function():void { this.made = true; };
            var p:Object = f.prototype;
            trace(typeof p);
            trace(p === f.prototype);
            trace(p.constructor === f);
            trace(p.hasOwnProperty("constructor"));
            trace(p.propertyIsEnumerable("constructor"));
            var keys:Array = [];
            for (var k:String in p) keys.push(k);
            trace(keys.length);
            p.shared = 5;
            var inst:Object = new f();
            trace(inst.made, inst.shared, inst.constructor === f);
            trace(inst instanceof f);

            var g:Function = function():void {};
            trace({} instanceof g);
            trace(g.prototype.constructor === g);
            var gi:Object = new g();
            trace(gi instanceof g);

            var h:Function = function():void {};
            var hi:Object = new h();
            trace(hi instanceof h);
            trace(hi.constructor === h);
            trace(h.prototype.isPrototypeOf(hi));

            var s:Function = function():void {};
            s.prototype = {tag: "set"};
            var si:Object = new s();
            trace(si.tag);
            trace(s.prototype.constructor === Object);

            var n:Function = function():void {};
            n.prototype = null;
            trace(n.prototype);
            var ni:Object = new n();
            trace(ni.constructor === Object);

            var m:Function = this.method;
            trace(m === this.method);
            trace(m.prototype === this.method.prototype);
            trace(m.prototype.constructor === m);

            var closures:Array = [];
            for (var i:int = 0; i < 3; i++) {
                closures.push(function():int { return i; });
            }
            trace(closures[0] === closures[1]);
            trace(closures[0].prototype === closures[1].prototype);
            trace(closures[2].prototype.constructor === closures[2]);
            trace(closures[1].prototype.constructor === closures[1]);
        }

        public function method():void {}
    }
}

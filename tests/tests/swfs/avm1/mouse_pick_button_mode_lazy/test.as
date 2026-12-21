stop();

function box(name, depth, color, x, y, w, h) {
    var mc = _root.createEmptyMovieClip(name, depth);
    mc.beginFill(color);
    mc.moveTo(x, y);
    mc.lineTo(x + w, y);
    mc.lineTo(x + w, y + h);
    mc.lineTo(x, y + h);
    mc.endFill();
    return mc;
}

var proto = {};
proto.__proto__ = MovieClip.prototype;
proto.onRollOver = function() { trace("rollover " + this._name); };

var viaProto = box("viaProto", 1, 0xFF0000, 10, 10, 80, 80);
viaProto.__proto__ = proto;

var mixedCase = box("mixedCase", 2, 0x00FF00, 110, 10, 80, 80);
mixedCase.ONROLLOVER = function() { trace("rollover " + this._name); };

var plain = box("plain", 3, 0x0000FF, 210, 10, 80, 80);
var inner = plain.createEmptyMovieClip("inner", 1);
inner.beginFill(0xFFFF00);
inner.moveTo(220, 20);
inner.lineTo(260, 20);
inner.lineTo(260, 60);
inner.lineTo(220, 60);
inner.endFill();
inner.onRollOver = function() { trace("rollover " + this._name); };

var withArea = box("withArea", 4, 0xFF00FF, 310, 10, 80, 80);
var area = withArea.createEmptyMovieClip("hitArea", 1);
area.beginFill(0x00FFFF);
area.moveTo(310, 210);
area.lineTo(390, 210);
area.lineTo(390, 290);
area.lineTo(310, 290);
area.endFill();
withArea.onRollOver = function() { trace("rollover " + this._name); };

var resolveArea = box("resolveArea", 5, 0x888888, 410, 210, 80, 80);
var resolveTarget = box("resolveTarget", 6, 0x444444, 410, 310, 80, 60);
resolveArea.__resolve = function(name) {
    if (name == "hitArea") {
        return _root.resolveTarget;
    }
    return undefined;
};
resolveArea.onRollOver = function() { trace("rollover " + this._name); };
trace("ready");

stop();

var phase = 0;

function fill(mc, color, x, y, w, h) {
    mc.beginFill(color);
    mc.moveTo(x, y);
    mc.lineTo(x + w, y);
    mc.lineTo(x + w, y + h);
    mc.lineTo(x, y + h);
    mc.endFill();
}

function box(name, depth, column, row) {
    var mc = _root.createEmptyMovieClip(name, depth);
    fill(mc, 0xFF0000, 10 + column * 50, 10 + row * 50, 40, 40);
    return mc;
}

function handler() {
}

function Base() {
}
Base.prototype = new MovieClip();
Base.prototype.onRelease = handler;

function Derived() {
}
Derived.prototype = new Base();
Derived.prototype.useSuper = function(clip) {
    clip.__proto__ = super;
};

var background = _root.createEmptyMovieClip("background", 1);
fill(background, 0x0000FF, 0, 0, 550, 300);
background.onRollOut = function() {
    trace("phase " + phase + " column " + Math.floor((_root._xmouse - 5) / 50) + " row " + Math.floor((_root._ymouse - 5) / 50));
};

var names = ["onDragOver", "onDragOut", "onPress", "onRelease", "onReleaseOutside", "onRollOut", "onRollOver"];
for (var i = 0; i < names.length; i++) {
    box("own" + i, 10 + i, i, 0)[names[i]] = handler;
}
box("mixedCase", 17, 7, 0).ONPRESS = handler;
box("undefinedHandler", 18, 8, 0).onPress = undefined;
box("otherHandler", 19, 9, 0).onEnterFrame = handler;

var level2 = {};
level2.__proto__ = MovieClip.prototype;
level2.onRollOut = handler;
var level1 = {};
level1.__proto__ = level2;
box("viaProto", 20, 0, 1).__proto__ = level2;
box("viaProtoProto", 21, 1, 1).__proto__ = level1;
box("childName", 22, 2, 1).createEmptyMovieClip("onPress", 1);
box("childMixedCase", 23, 3, 1).createEmptyMovieClip("ONRELEASE", 1);
box("virtualHandler", 24, 4, 1).addProperty("onPress", function() { trace("unexpected getter call"); }, null);
var derived = new Derived();
derived.useSuper(box("viaSuper", 25, 5, 1));
box("noProto", 26, 6, 1).__proto__ = null;
box("primitiveProto", 27, 7, 1).__proto__ = 5;
box("clipAsProto", 28, 8, 1).__proto__ = _root.childName;
box("plain", 29, 9, 1);

var steps = [
    function() {
        delete _root.own2.onPress;
        delete level2.onRollOut;
        _root.childName.onPress.removeMovieClip();
        _root.childMixedCase.createEmptyMovieClip("onRollOver", 2);
        _root.otherHandler.onReleaseOutside = handler;
        _root.plain.__proto__ = Base.prototype;
        _root.noProto.onDragOut = handler;
    },
    function() {
        delete _root.otherHandler.onReleaseOutside;
        _root.plain.__proto__ = MovieClip.prototype;
        MovieClip.prototype.onDragOver = handler;
    },
    function() {
        delete MovieClip.prototype.onDragOver;
        Object.prototype.onRelease = handler;
    },
    function() {
        delete Object.prototype.onRelease;
    }
];

var listener = {};
listener.onMouseMove = function() {
    if (_root._ymouse > 350) {
        steps[phase]();
        phase++;
        trace("phase " + phase);
    }
};
Mouse.addListener(listener);
trace("ready");

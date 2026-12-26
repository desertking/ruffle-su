function makeClip(name, depth, size) {
    var clip = _root.createEmptyMovieClip(name, depth);
    clip.beginFill(0x336699);
    clip.moveTo(0, 0);
    clip.lineTo(size, 0);
    clip.lineTo(size, size);
    clip.lineTo(0, size);
    clip.lineTo(0, 0);
    clip.endFill();
    clip.onRollOver = function() { trace("frame " + frames + ": " + name + ".onRollOver"); };
    clip.onRollOut = function() { trace("frame " + frames + ": " + name + ".onRollOut"); };
    return clip;
}

var under = makeClip("under", 1, 200);
var over = makeClip("over", 2, 150);
var frames = 0;

_root.onEnterFrame = function() {
    frames++;
    if (frames == 4) {
        trace("hide over");
        over._visible = false;
    } else if (frames == 7) {
        trace("hide under");
        under._visible = false;
    } else if (frames == 10) {
        trace("show both");
        over._visible = true;
        under._visible = true;
    } else if (frames == 13) {
        trace("done");
    }
};

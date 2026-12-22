package {
    import flash.display.MovieClip;
    import flash.events.Event;

    public class Test extends MovieClip {
        public var target:MovieClip;
        public var settled:MovieClip;
        public var other:MovieClip;
        public var orphan:MovieClip;
        private var ticks:int = 0;
        private var kept:MovieClip;

        public function Test() {
            stop();
            addEventListener(Event.EXIT_FRAME, onExitFrame);
            addEventListener(Event.ENTER_FRAME, onEnterFrame);
        }

        private function script(label:String):Function {
            return function():void {
                trace("frame script: " + label + " (parent " + (this.parent ? this.parent.name : "null") + ")");
            };
        }

        private function onEnterFrame(e:Event):void {
            trace("enterFrame " + ticks);
            if (ticks == 3) {
                settled.addChild(other.getChildAt(0));
                target.gotoAndStop(1);
                trace("settled children: " + settled.numChildren);
            }
        }

        private function onExitFrame(e:Event):void {
            ticks++;
            trace("exitFrame " + ticks);
            if (ticks == 1) {
                kept = orphan;
                removeChild(kept);
            } else if (ticks == 2) {
                var inner:MovieClip = MovieClip(settled.getChildAt(0));
                inner.addFrameScript(0, script("settled inner"));
                MovieClip(kept.getChildAt(0)).addFrameScript(0, script("orphan inner"));
                trace("before goto");
                target.gotoAndStop(2);
                trace("after goto, kid: " + target.getChildByName("kid"));
            } else if (ticks == 4) {
                var added:MovieClip = new MovieClip();
                added.name = "added";
                added.addFrameScript(0, script("added"));
                settled.addChild(added);
                trace("before second goto");
                target.gotoAndStop(2);
                trace("after second goto");
            }
        }
    }
}

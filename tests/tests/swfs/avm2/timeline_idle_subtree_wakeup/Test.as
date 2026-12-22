package {
    import flash.display.MovieClip;
    import flash.events.Event;

    public class Test extends MovieClip {
        public var holder:Holder;
        private var tick:int = 0;
        private var extra:Anim = null;

        public function Test() {
            addEventListener(Event.ENTER_FRAME, onEnterFrame);
        }

        private function report():void {
            var line:String = "tick " + tick + ":";
            line += " a1=" + holder.mid1.anim.currentFrame;
            line += " a2=" + holder.mid2.anim.currentFrame;
            line += " a4=" + holder.mid4.anim.currentFrame;
            if (extra) {
                line += " extra=" + extra.currentFrame;
            }
            trace(line);
        }

        private function onEnterFrame(e:Event):void {
            tick++;
            report();
            switch (tick) {
                case 4:
                    trace("play() on a deep idle clip");
                    holder.mid1.anim.play();
                    break;
                case 7:
                    trace("gotoAndStop(3) on another deep idle clip");
                    holder.mid2.anim.gotoAndStop(3);
                    break;
                case 10:
                    trace("addChild of an already playing clip into an idle subtree");
                    extra = new Anim();
                    extra.addFrameScript(1, function():void {
                        trace("extra frame script on frame 2 ran");
                    });
                    extra.play();
                    holder.mid3.addChild(extra);
                    break;
                case 14:
                    trace("stop() and removeChild");
                    extra.stop();
                    holder.mid3.removeChild(extra);
                    break;
                case 16:
                    trace("gotoAndPlay(2) on the removed clip and re-add it");
                    extra.gotoAndPlay(2);
                    holder.mid3.addChild(extra);
                    break;
                case 20:
                    trace("addFrameScript on the current frame of an idle clip");
                    holder.mid4.anim.addFrameScript(0, function():void {
                        trace("frame script on frame 1 ran");
                    });
                    break;
                case 23:
                    removeEventListener(Event.ENTER_FRAME, onEnterFrame);
                    break;
            }
        }
    }
}

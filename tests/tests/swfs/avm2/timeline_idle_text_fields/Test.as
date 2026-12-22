package {
    import flash.display.MovieClip;
    import flash.events.Event;
    import flash.text.TextField;

    public class Test extends MovieClip {
        public var holder:Holder;
        private var tick:int = 0;
        private var extra:Anim = null;
        private var dynamicField:TextField = null;

        public function Test() {
            addEventListener(Event.ENTER_FRAME, onEnterFrame);
        }

        private function report():void {
            var line:String = "tick " + tick + ":";
            line += " a1=" + holder.mid1.anim.currentFrame;
            line += " a2=" + holder.mid2.anim.currentFrame;
            line += " a3=" + holder.mid3.anim.currentFrame;
            line += " label3=" + holder.mid3.label.text;
            if (extra) {
                line += " extra=" + extra.currentFrame;
            }
            trace(line);
        }

        private function onEnterFrame(e:Event):void {
            tick++;
            if (tick == 1) {
                dynamicField = new TextField();
                dynamicField.text = "dynamic";
                holder.mid3.addChild(dynamicField);
                trace("added a TextField to mid3, children: " + holder.mid3.numChildren);
            }
            report();
            switch (tick) {
                case 4:
                    trace("play() on a clip next to a timeline TextField");
                    holder.mid1.anim.play();
                    break;
                case 7:
                    trace("gotoAndStop(3) on a clip next to a timeline TextField");
                    holder.mid2.anim.gotoAndStop(3);
                    break;
                case 9:
                    trace("change the text of an idle TextField");
                    holder.mid3.label.text = "changed";
                    break;
                case 10:
                    trace("addChild of a playing clip next to two TextFields");
                    extra = new Anim();
                    extra.addFrameScript(1, function():void {
                        trace("extra frame script on frame 2 ran");
                    });
                    extra.play();
                    holder.mid3.addChild(extra);
                    break;
                case 14:
                    trace("stop() the extra clip and remove the dynamic TextField");
                    extra.stop();
                    holder.mid3.removeChild(dynamicField);
                    break;
                case 16:
                    trace("play() a clip whose subtree only holds a TextField now");
                    holder.mid3.anim.play();
                    break;
                case 19:
                    trace("addFrameScript on the current frame of mid2");
                    holder.mid2.addFrameScript(0, function():void {
                        trace("mid2 frame script on frame 1 ran");
                    });
                    break;
                case 21:
                    removeEventListener(Event.ENTER_FRAME, onEnterFrame);
                    break;
            }
        }
    }
}

package {
    import flash.display.MovieClip;
    import flash.display.Sprite;
    import flash.events.Event;

    public class Test extends MovieClip {
        private var tick:int = 0;
        private var loose:Array = [];
        private var holder:Sprite = new Sprite();
        private var removed:Anim = new Anim();
        private var ticker:Anim = new Anim();
        private var box:Sprite = new Sprite();
        private var inBox:Anim = new Anim();

        public function Test() {
            for (var i:int = 0; i < 3; i++) {
                loose.push(new Anim());
            }
            loose[2].addFrameScript(2, function():void {
                trace("loose[2] frame script on frame 3 ran");
            });
            holder.addChild(removed);
            addChild(holder);
            addChild(ticker);
            box.addChild(inBox);
            addEventListener(Event.ENTER_FRAME, onEnterFrame);
        }

        private function report():void {
            trace("tick " + tick + ": l0=" + loose[0].currentFrame + " l1=" + loose[1].currentFrame + " l2=" + loose[2].currentFrame + " removed=" + removed.currentFrame + " inBox=" + inBox.currentFrame);
        }

        private function onEnterFrame(e:Event):void {
            tick++;
            report();
            ticker.gotoAndStop(tick % 3 + 1);
            switch (tick) {
                case 3:
                    trace("play() on an orphan that was never added");
                    loose[0].play();
                    break;
                case 5:
                    trace("remove a stopped clip from the stage");
                    holder.removeChild(removed);
                    break;
                case 8:
                    trace("play() on the removed clip");
                    removed.play();
                    break;
                case 11:
                    trace("stop() everything, gotoAndStop(3) on an idle orphan");
                    loose[0].stop();
                    removed.stop();
                    loose[1].gotoAndStop(3);
                    break;
                case 13:
                    trace("gotoAndPlay(2) on an orphan with a frame script on frame 3");
                    loose[2].gotoAndPlay(2);
                    break;
                case 16:
                    trace("addFrameScript on the current frame of an idle orphan");
                    loose[1].addFrameScript(2, function():void {
                        trace("loose[1] frame script on frame 3 ran");
                    });
                    break;
                case 18:
                    trace("play() a clip inside an orphaned container");
                    inBox.play();
                    break;
                case 21:
                    trace("add the removed clip back");
                    holder.addChild(removed);
                    removed.gotoAndPlay(1);
                    break;
                case 23:
                    removeEventListener(Event.ENTER_FRAME, onEnterFrame);
                    break;
            }
        }
    }
}

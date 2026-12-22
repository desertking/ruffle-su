package {
    import flash.display.MovieClip;
    import flash.display.SimpleButton;
    import flash.events.Event;

    public class Test extends MovieClip {
        private var tick:int = 0;
        private var up:Anim = new Anim();
        private var over:Anim = new Anim();
        private var down:Anim = new Anim();
        private var hit:Anim = new Anim();
        private var button:SimpleButton;

        public function Test() {
            button = new SimpleButton(up, over, down, hit);
            addChild(button);
            addEventListener(Event.ENTER_FRAME, onEnterFrame);
        }

        private function report():void {
            trace("tick " + tick + ": up=" + up.currentFrame + " over=" + over.currentFrame + " down=" + down.currentFrame + " hit=" + hit.currentFrame);
        }

        private function onEnterFrame(e:Event):void {
            tick++;
            report();
            switch (tick) {
                case 4:
                    trace("play() on the current state");
                    up.play();
                    break;
                case 7:
                    trace("stop() the current state, play() a hidden state");
                    up.stop();
                    over.play();
                    break;
                case 10:
                    trace("gotoAndStop(3) on another hidden state");
                    over.stop();
                    down.gotoAndStop(3);
                    break;
                case 12:
                    trace("addFrameScript on the current frame of the hit state");
                    hit.addFrameScript(0, function():void {
                        trace("hit frame script on frame 1 ran");
                    });
                    break;
                case 14:
                    trace("replace the over state with a playing clip");
                    var fresh:Anim = new Anim();
                    fresh.play();
                    button.overState = fresh;
                    over = fresh;
                    break;
                case 17:
                    trace("gotoAndPlay(2) on the up state");
                    up.gotoAndPlay(2);
                    break;
                case 19:
                    removeEventListener(Event.ENTER_FRAME, onEnterFrame);
                    break;
            }
        }
    }
}

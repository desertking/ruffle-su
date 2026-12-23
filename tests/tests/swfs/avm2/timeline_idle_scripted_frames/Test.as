package {
    import flash.display.MovieClip;
    import flash.display.Sprite;
    import flash.events.Event;

    public class Test extends MovieClip {
        private var tick:int = 0;
        private var onStage:Anim;
        private var orphan:Anim;
        private var holder:Sprite = new Sprite();
        private var ticker:Anim = new Anim();

        private function scripted(name:String):Anim {
            var clip:Anim = new Anim();
            clip.addFrameScript(0, function():void {
                trace(name + " frame 1 script");
                clip.stop();
            }, 1, function():void {
                trace(name + " frame 2 script");
                clip.stop();
            }, 2, function():void {
                trace(name + " frame 3 script");
                clip.stop();
            });
            return clip;
        }

        public function Test() {
            onStage = scripted("onStage");
            orphan = scripted("orphan");
            holder.addChild(onStage);
            addChild(holder);
            addChild(ticker);
            addEventListener(Event.ENTER_FRAME, onEnterFrame);
        }

        private function onEnterFrame(e:Event):void {
            tick++;
            trace("tick " + tick + ": onStage=" + onStage.currentFrame + " orphan=" + orphan.currentFrame);
            ticker.gotoAndStop(tick % 3 + 1);
            switch (tick) {
                case 3:
                    trace("gotoAndStop(2) on both");
                    onStage.gotoAndStop(2);
                    orphan.gotoAndStop(2);
                    break;
                case 6:
                    trace("gotoAndStop(2) again on both");
                    onStage.gotoAndStop(2);
                    orphan.gotoAndStop(2);
                    break;
                case 8:
                    trace("remove the clip on stage");
                    holder.removeChild(onStage);
                    break;
                case 10:
                    trace("play() both");
                    onStage.play();
                    orphan.play();
                    break;
                case 13:
                    trace("gotoAndPlay(1) on the removed clip and add it back");
                    onStage.gotoAndPlay(1);
                    holder.addChild(onStage);
                    break;
                case 16:
                    trace("replace the frame script of the orphan's current frame");
                    orphan.addFrameScript(orphan.currentFrame - 1, function():void {
                        trace("orphan replaced script");
                    });
                    break;
                case 18:
                    trace("nextFrame() on both");
                    onStage.nextFrame();
                    orphan.nextFrame();
                    break;
                case 21:
                    removeEventListener(Event.ENTER_FRAME, onEnterFrame);
                    break;
            }
        }
    }
}

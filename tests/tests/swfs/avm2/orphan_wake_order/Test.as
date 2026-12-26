package {
    import flash.display.MovieClip;
    import flash.display.Sprite;
    import flash.events.Event;

    public class Test extends MovieClip {
        private var tick:int = 0;
        private var clips:Array = [];
        private var holder:Sprite = new Sprite();
        private var chain:Boolean = false;

        public function Test() {
            for (var i:int = 0; i < 5; i++) {
                var clip:Anim = new Anim();
                clips.push(clip);
                clip.addFrameScript(1, script(i, 2), 2, script(i, 3));
            }
            addChild(holder);
            addEventListener(Event.ENTER_FRAME, onEnterFrame);
        }

        private function script(index:int, frame:int):Function {
            return function():void {
                trace("clip " + index + " frame " + frame);
                if (frame == 3) {
                    clips[index].gotoAndStop(1);
                }
                if (chain && index == 2 && frame == 2) {
                    trace("clip 2 wakes 4 and 0");
                    clips[4].play();
                    clips[0].play();
                }
            };
        }

        private function onEnterFrame(e:Event):void {
            tick++;
            trace("tick " + tick);
            switch (tick) {
                case 4:
                    trace("wake 3, 0, 2");
                    clips[3].play();
                    clips[0].play();
                    clips[2].play();
                    break;
                case 10:
                    trace("wake 2, which wakes others");
                    chain = true;
                    clips[2].play();
                    break;
                case 15:
                    chain = false;
                    trace("add and remove 1 within a tick, add 0");
                    holder.addChild(clips[1]);
                    holder.removeChild(clips[1]);
                    holder.addChild(clips[0]);
                    break;
                case 17:
                    trace("remove 0, wake all");
                    holder.removeChild(clips[0]);
                    for (var i:int = 0; i < 5; i++) {
                        clips[i].play();
                    }
                    break;
                case 23:
                    trace("wake all again");
                    for (var j:int = 4; j >= 0; j--) {
                        clips[j].play();
                    }
                    break;
                case 28:
                    removeEventListener(Event.ENTER_FRAME, onEnterFrame);
                    break;
            }
        }
    }
}

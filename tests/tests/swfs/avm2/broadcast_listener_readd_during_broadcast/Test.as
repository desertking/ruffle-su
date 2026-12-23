package {
    import flash.display.MovieClip;
    import flash.display.Sprite;
    import flash.events.Event;

    public class Test extends MovieClip {
        private var tick:int = 0;
        private var nested:Boolean = false;
        private var anim:Anim = new Anim();
        private var objects:Array = [];
        private var enterHandlers:Array = [];
        private var exitHandlers:Array = [];

        public function Test() {
            addEventListener(Event.ENTER_FRAME, onEnterFrame);
            addChild(anim);
            for (var i:int = 0; i < 6; i++) {
                objects.push(new Sprite());
                enterHandlers.push(makeEnterHandler(i));
                exitHandlers.push(makeExitHandler(i));
                addEnter(i);
                addExit(i);
            }
        }

        private function addEnter(i:int):void {
            objects[i].addEventListener(Event.ENTER_FRAME, enterHandlers[i]);
        }

        private function removeEnter(i:int):void {
            objects[i].removeEventListener(Event.ENTER_FRAME, enterHandlers[i]);
        }

        private function addExit(i:int):void {
            objects[i].addEventListener(Event.EXIT_FRAME, exitHandlers[i]);
        }

        private function removeExit(i:int):void {
            objects[i].removeEventListener(Event.EXIT_FRAME, exitHandlers[i]);
        }

        private function onEnterFrame(e:Event):void {
            tick++;
            trace("tick " + tick);
        }

        private function makeEnterHandler(i:int):Function {
            return function(e:Event):void {
                trace("  enterFrame " + i);
                if (i != 2) {
                    return;
                }
                switch (tick) {
                    case 1:
                        trace("  remove 0, 1 and 4");
                        removeEnter(0);
                        removeEnter(1);
                        removeEnter(4);
                        break;
                    case 3:
                        trace("  add 0 and 1, which come before 2");
                        addEnter(0);
                        addEnter(1);
                        break;
                    case 5:
                        trace("  add 4, which comes after 2");
                        addEnter(4);
                        break;
                    case 6:
                        trace("  remove 1, 2 and 3");
                        removeEnter(1);
                        removeEnter(2);
                        removeEnter(3);
                        break;
                }
            };
        }

        private function makeExitHandler(i:int):Function {
            return function(e:Event):void {
                trace("  exitFrame " + i + (nested ? " (nested)" : ""));
                if (i != 2 || nested) {
                    return;
                }
                switch (tick) {
                    case 8:
                        trace("  remove 0 and 1, then run a nested frame");
                        removeExit(0);
                        removeExit(1);
                        runNestedFrame(2);
                        break;
                    case 10:
                        trace("  add 0 and 1, then run a nested frame");
                        addExit(0);
                        addExit(1);
                        runNestedFrame(3);
                        break;
                }
            };
        }

        private function runNestedFrame(frame:int):void {
            nested = true;
            anim.gotoAndStop(frame);
            nested = false;
            trace("  nested frame done");
        }
    }
}

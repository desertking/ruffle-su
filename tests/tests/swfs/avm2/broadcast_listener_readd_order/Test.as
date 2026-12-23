package {
    import flash.display.MovieClip;
    import flash.display.Shape;
    import flash.display.Sprite;
    import flash.events.Event;

    public class Test extends MovieClip {
        private var tick:int = 0;
        private var objects:Array = [];
        private var handlers:Array = [];

        public function Test() {
            for (var i:int = 0; i < 4; i++) {
                var o:Sprite = new Sprite();
                o.name = "o" + i;
                if (i % 2 == 0) {
                    addChild(o);
                }
                objects.push(o);
                handlers.push(makeHandler(o.name));
                o.addEventListener(Event.ENTER_FRAME, handlers[i]);
                o.addEventListener(Event.EXIT_FRAME, makeExitHandler(o.name));
            }
            addEventListener(Event.ENTER_FRAME, onEnterFrame);
        }

        private function makeHandler(name:String):Function {
            return function(e:Event):void {
                trace("  enterFrame " + name);
            };
        }

        private function makeExitHandler(name:String):Function {
            return function(e:Event):void {
                if (tick % 3 == 0) {
                    trace("  exitFrame " + name);
                }
            };
        }

        private function onEnterFrame(e:Event):void {
            tick++;
            trace("tick " + tick);
            switch (tick) {
                case 2:
                    trace("remove the enterFrame listener of o1 and o2");
                    objects[1].removeEventListener(Event.ENTER_FRAME, handlers[1]);
                    objects[2].removeEventListener(Event.ENTER_FRAME, handlers[2]);
                    break;
                case 4:
                    trace("add o2's listener back, then o1's");
                    objects[2].addEventListener(Event.ENTER_FRAME, handlers[2]);
                    objects[1].addEventListener(Event.ENTER_FRAME, handlers[1]);
                    break;
                case 6:
                    trace("remove and immediately re-add o0's listener");
                    objects[0].removeEventListener(Event.ENTER_FRAME, handlers[0]);
                    objects[0].addEventListener(Event.ENTER_FRAME, handlers[0]);
                    break;
                case 7:
                    removeEventListener(Event.ENTER_FRAME, onEnterFrame);
                    break;
            }
        }
    }
}

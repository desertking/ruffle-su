package {
    import flash.display.MovieClip;
    import flash.display.Shape;
    import flash.text.TextField;
    import flash.events.Event;

    public class Test extends MovieClip {
        private var shape:Shape = new Shape();
        private var label:TextField = new TextField();
        private var nested:MovieClip = new MovieClip();
        private var ticks:int;

        public function Test() {
            addChild(shape);
            addChild(nested);
            addChild(label);
            nested.addChild(new Shape());
            nested.addEventListener(Event.FRAME_CONSTRUCTED, check);
        }

        private function check(e:Event):void {
            trace(++ticks, shape.parent == this, label.parent == this, nested.numChildren);
            if (ticks == 1) {
                nested.addChild(label);
            }
        }
    }
}

package {
    import flash.display.Bitmap;
    import flash.display.BitmapData;
    import flash.display.MovieClip;
    import flash.display.Shape;
    import flash.display.Sprite;
    import flash.events.Event;
    import flash.geom.Rectangle;

    public class Test extends MovieClip {
        public var outer:Outer;
        private var tick:int = 0;
        private var root2:Sprite;
        private var mid:Sprite;
        private var shape:Shape;
        private var leaf:Sprite;
        private var bitmap:Bitmap;

        public function Test() {
            root2 = new Sprite();
            mid = new Sprite();
            leaf = new Sprite();
            shape = new Shape();
            shape.graphics.beginFill(0xFF0000);
            shape.graphics.drawRect(0, 0, 20, 10);
            shape.graphics.endFill();
            bitmap = new Bitmap(new BitmapData(5, 5, false, 0));
            leaf.addChild(shape);
            mid.addChild(leaf);
            mid.addChild(bitmap);
            root2.addChild(mid);
            addChild(root2);
            addEventListener(Event.ENTER_FRAME, onEnterFrame);
        }

        private function report(label:String):void {
            trace(label + ": root " + root2.width + "x" + root2.height + ", mid " + mid.width + "x" + mid.height + ", outer " + outer.width + "x" + outer.height);
        }

        private function onEnterFrame(e:Event):void {
            tick++;
            switch (tick) {
                case 1:
                    report("initial");
                    report("again");
                    leaf.x = 100;
                    report("child moved");
                    leaf.scaleY = 3;
                    report("child scaled");
                    shape.graphics.drawRect(0, 0, 50, 50);
                    report("grandchild graphics changed");
                    leaf.graphics.beginFill(0x00FF00);
                    leaf.graphics.drawRect(-200, 0, 10, 10);
                    report("container graphics changed");
                    var extra:Shape = new Shape();
                    extra.graphics.beginFill(0);
                    extra.graphics.drawRect(0, 0, 400, 1);
                    mid.addChild(extra);
                    report("child added");
                    mid.removeChild(extra);
                    report("child removed");
                    bitmap.bitmapData = new BitmapData(300, 7, false, 0);
                    report("bitmapData replaced");
                    mid.setChildIndex(bitmap, 0);
                    report("children reordered");
                    leaf.transform.matrix = leaf.transform.matrix;
                    leaf.rotation = 45;
                    report("child rotated");
                    report("outer before timeline");
                    outer.timeline.gotoAndStop(2);
                    report("timeline character replaced");
                    outer.timeline.gotoAndStop(3);
                    report("timeline child removed");
                    outer.timeline.gotoAndStop(1);
                    report("timeline rewound");
                    mid.scrollRect = new Rectangle(0, 0, 30, 30);
                    break;
                case 2:
                    report("scrollRect applied");
                    mid.scrollRect = null;
                    break;
                case 3:
                    report("scrollRect removed");
                    removeEventListener(Event.ENTER_FRAME, onEnterFrame);
                    break;
            }
        }
    }
}

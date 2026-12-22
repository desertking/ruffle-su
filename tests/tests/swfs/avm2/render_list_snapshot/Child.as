package {
    import flash.display.MovieClip;

    public class Child extends MovieClip {
        public function Child() {
            addFrameScript(0, onFrame);
        }

        private function onFrame():void {
            trace(name, parent.getChildIndex(this));
            if (name == "first") {
                parent.addChildAt(new MovieClip(), 0);
            }
        }
    }
}

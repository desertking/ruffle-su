package {
    import flash.display.MovieClip;

    public class Target extends MovieClip {
        public var kid:MovieClip;

        public function Target() {
            stop();
            trace("Target constructed: " + name);
        }
    }
}

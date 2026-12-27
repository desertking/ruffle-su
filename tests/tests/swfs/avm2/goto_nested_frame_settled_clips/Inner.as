package {
    import flash.display.MovieClip;

    public class Inner extends MovieClip {
        public function Inner() {
            trace("Inner constructed: " + name);
        }
    }
}

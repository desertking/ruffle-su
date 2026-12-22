package {
    import flash.display.FrameLabel;
    import flash.display.MovieClip;
    import flash.display.Scene;

    public class Test extends MovieClip {
        public function Test() {
            stop();
            var scene:Scene = currentScene;
            trace("name: '" + scene.name + "', numFrames: " + scene.numFrames);
            var labels:Array = scene.labels;
            trace("same array: " + (labels === scene.labels));
            for each (var label:FrameLabel in labels) {
                trace("label " + label.name + " at " + label.frame);
            }
            var first:Scene = scenes[0];
            trace("scenes: " + scenes.length + ", fresh object: " + (first !== scenes[0]));
            trace("labels via scenes: " + first.labels.length + ", fresh labels: " + (first.labels[0] !== labels[0]));
            var custom:Scene = new Scene("custom", null, 4);
            trace("custom labels: " + custom.labels);
            var given:Array = [new FrameLabel("x", 2)];
            trace("given labels kept: " + (new Scene("given", given, 2).labels === given));
            trace("currentLabels: " + currentLabels.length);
        }
    }
}

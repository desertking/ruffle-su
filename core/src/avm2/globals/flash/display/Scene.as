package flash.display {
    public final class Scene {
        [Ruffle(NativeAccessible)]
        private var _name:String;

        [Ruffle(NativeAccessible)]
        private var _labels:Array;

        [Ruffle(NativeAccessible)]
        private var _numFrames:int;

        [Ruffle(NativeAccessible)]
        private var _labelsClip:MovieClip;

        [Ruffle(NativeAccessible)]
        private var _labelsStart:int;

        public function Scene(name:String, labels:Array, numFrames:int) {
            this._name = name;
            this._labels = labels;
            this._numFrames = numFrames;
        }

        public function get name():String {
            return this._name;
        }

        public function get labels():Array {
            if (this._labelsClip != null) {
                this._labels = this.createLabels();
                this._labelsClip = null;
            }
            return this._labels;
        }

        public function get numFrames():int {
            return this._numFrames;
        }

        private native function createLabels():Array;
    }
}

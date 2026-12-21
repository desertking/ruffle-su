package {
    import flash.display.Sprite;
    import flash.utils.Dictionary;

    public class Test extends Sprite {
        public function Test() {
            var dict:Dictionary = new Dictionary();
            for (var i:int = 0; i < 10; i++) {
                dict[i] = i;
            }
            var keys:Array = [];
            for (var key:* in dict) {
                keys.push(key);
            }
            trace("Dictionary keys: " + keys.join(","));

            var values:Array = [];
            for each (var value:* in dict) {
                values.push(value);
            }
            trace("Dictionary values: " + values.join(","));

            var obj:Object = {};
            for (i = 0; i < 10; i++) {
                obj[i] = i;
            }
            keys = [];
            for (key in obj) {
                keys.push(key);
            }
            trace("Object keys: " + keys.join(","));
        }
    }
}

package {
    import flash.display.Sprite;
    import flash.geom.Matrix;
    import starling.utils.VertexData;

    public class Test extends Sprite {
        public function Test() {
            run(false);
            run(true);
            alphas();
            errors(new VertexData(4), "class");
            errors(new Doubled(4), "subclass");
        }

        private function fill(data:VertexData):VertexData {
            for (var i:int = 0; i < data.rawData.length; i++) {
                data.rawData[i] = i % 8 == 5 ? 0.25 + i / 64 : (i * 37 % 11) / 7;
            }
            return data;
        }

        private function run(premultiplied:Boolean):void {
            var source:VertexData = fill(new VertexData(4, premultiplied));
            var target:VertexData = new VertexData(8, premultiplied);
            trace("premultiplied", premultiplied);

            source.copyTo(target);
            source.copyTo(target, 5, 1, 3);
            source.copyTo(target, 4, 0, 1);
            source.copyTo(target, 7, 3, 1);
            source.copyTo(target, 0, 9);
            trace("copy", target.rawData);

            target.copyTo(target, 1, 0, 4);
            trace("self copy", target.rawData);

            var matrix:Matrix = new Matrix(1.5, 0.25, -0.75, 2, 10, -20.125);
            target.transformVertex(2, matrix, 4);
            target.transformVertex(0, matrix);
            target.transformVertex(1, matrix, 0);
            target.transformVertex(1, matrix, -3);
            trace("transform", target.rawData);

            target.scaleAlpha(0, 1, 8);
            target.scaleAlpha(0, 0.999, 4);
            target.scaleAlpha(4, 0.5, -1);
            target.scaleAlpha(6, 0.25);
            target.scaleAlpha(7, 3, 100);
            target.scaleAlpha(1, NaN);
            trace("alpha", target.rawData);
            (target as Object).scaleAlpha("2", "0.5", 1.9);
            trace("coerced", target.rawData);
        }

        private function alphas():void {
            for each (var alpha:Number in [0, 0.0005, 0.001, 0.5, 1, -1, Infinity]) {
                var data:VertexData = new VertexData(2, true);
                data.setColor(0, 0x12ABFF);
                data.setColor(1, 0xFFFFFF);
                data.scaleAlpha(0, alpha, 2);
                data.scaleAlpha(0, 2, 2);
                trace(alpha, data.rawData, data.getColor(0).toString(16));
            }
            data = new VertexData(1, true);
            data.rawData[2] = 1;
            data.rawData[5] = 0;
            data.scaleAlpha(0, 0.5);
            trace("transparent", data.rawData);
        }

        private function errors(data:VertexData, name:String):void {
            fill(data);
            attempt(name + " copy to null", data, function():void { data.copyTo(null); });
            attempt(name + " copy past end", data, function():void { fill(new VertexData(3)).copyTo(data, 2); });
            attempt(name + " copy to -1", data, function():void { fill(new VertexData(3)).copyTo(data, -1); });
            attempt(name + " copy from -1", data, function():void { data.copyTo(new VertexData(9), 0, -1); });
            attempt(name + " null matrix", data, function():void { data.transformVertex(0, null); });
            attempt(name + " transform past end", data, function():void { data.transformVertex(3, new Matrix(2, 0, 0, 2), 2); });
            attempt(name + " transform -1", data, function():void { data.transformVertex(-1, new Matrix()); });
            attempt(name + " alpha -1", data, function():void { data.scaleAlpha(-1, 0.5, 2); });
            attempt(name + " alpha", data, function():void { data.scaleAlpha(0, 0.5, 2); });
            attempt(name + " arguments", data, function():void { (data as Object).scaleAlpha(0); });
        }

        private function attempt(name:String, data:VertexData, f:Function):void {
            var result:String = "ok";
            try {
                f();
            } catch (e:Error) {
                result = "error " + e.errorID;
            }
            trace(name, result, data.rawData);
        }
    }
}

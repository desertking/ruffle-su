package starling.utils {
    import flash.geom.Matrix;
    import flash.geom.Point;

    public class VertexData {
        public static const ELEMENTS_PER_VERTEX:int = 8;
        public static const POSITION_OFFSET:int = 0;
        public static const COLOR_OFFSET:int = 2;
        public static const TEXCOORD_OFFSET:int = 6;

        private var mRawData:Vector.<Number>;
        private var mPremultipliedAlpha:Boolean;
        private var mNumVertices:int;

        private static var sHelperPoint:Point = new Point();

        public function VertexData(numVertices:int, premultipliedAlpha:Boolean = false) {
            mRawData = new <Number>[];
            mPremultipliedAlpha = premultipliedAlpha;
            this.numVertices = numVertices;
        }

        public function copyTo(targetData:VertexData, targetVertexID:int = 0,
                               vertexID:int = 0, numVertices:int = -1):void {
            if (numVertices < 0 || vertexID + numVertices > mNumVertices)
                numVertices = mNumVertices - vertexID;

            var targetRawData:Vector.<Number> = targetData.mRawData;
            var targetIndex:int = targetVertexID * ELEMENTS_PER_VERTEX;
            var sourceIndex:int = vertexID * ELEMENTS_PER_VERTEX;
            var dataLength:int = numVertices * ELEMENTS_PER_VERTEX;

            for (var i:int = sourceIndex; i < dataLength; ++i)
                targetRawData[int(targetIndex++)] = mRawData[i];
        }

        public function setColor(vertexID:int, color:uint):void {
            var offset:int = getOffset(vertexID) + COLOR_OFFSET;
            var multiplier:Number = mPremultipliedAlpha ? mRawData[int(offset + 3)] : 1.0;
            mRawData[offset] = ((color >> 16) & 0xff) / 255.0 * multiplier;
            mRawData[int(offset + 1)] = ((color >> 8) & 0xff) / 255.0 * multiplier;
            mRawData[int(offset + 2)] = (color & 0xff) / 255.0 * multiplier;
        }

        public function getColor(vertexID:int):uint {
            var offset:int = getOffset(vertexID) + COLOR_OFFSET;
            var divisor:Number = mPremultipliedAlpha ? mRawData[int(offset + 3)] : 1.0;

            if (divisor == 0) return 0;
            else {
                var red:Number = mRawData[offset] / divisor;
                var green:Number = mRawData[int(offset + 1)] / divisor;
                var blue:Number = mRawData[int(offset + 2)] / divisor;

                return (int(red * 255) << 16) | (int(green * 255) << 8) | int(blue * 255);
            }
        }

        public function setAlpha(vertexID:int, alpha:Number):void {
            var offset:int = getOffset(vertexID) + COLOR_OFFSET + 3;

            if (mPremultipliedAlpha) {
                if (alpha < 0.001) alpha = 0.001;
                var color:uint = getColor(vertexID);
                mRawData[offset] = alpha;
                setColor(vertexID, color);
            } else {
                mRawData[offset] = alpha;
            }
        }

        public function getAlpha(vertexID:int):Number {
            var offset:int = getOffset(vertexID) + COLOR_OFFSET + 3;
            return mRawData[offset];
        }

        public function transformVertex(vertexID:int, matrix:Matrix, numVertices:int = 1):void {
            var offset:int = getOffset(vertexID) + POSITION_OFFSET;

            for (var i:int = 0; i < numVertices; ++i) {
                var x:Number = mRawData[offset];
                var y:Number = mRawData[int(offset + 1)];

                mRawData[offset] = matrix.a * x + matrix.c * y + matrix.tx;
                mRawData[int(offset + 1)] = matrix.d * y + matrix.b * x + matrix.ty;

                offset += ELEMENTS_PER_VERTEX;
            }
        }

        public function scaleAlpha(vertexID:int, alpha:Number, numVertices:int = 1):void {
            if (alpha == 1.0) return;
            if (numVertices < 0 || vertexID + numVertices > mNumVertices)
                numVertices = mNumVertices - vertexID;

            var i:int;

            if (mPremultipliedAlpha) {
                for (i = 0; i < numVertices; ++i)
                    setAlpha(vertexID + i, getAlpha(vertexID + i) * alpha);
            } else {
                var offset:int = getOffset(vertexID) + COLOR_OFFSET + 3;
                for (i = 0; i < numVertices; ++i)
                    mRawData[int(offset + i * ELEMENTS_PER_VERTEX)] = mRawData[int(offset + i * ELEMENTS_PER_VERTEX)] * alpha;
            }
        }

        private function getOffset(vertexID:int):int {
            return vertexID * ELEMENTS_PER_VERTEX;
        }

        public function get numVertices():int {
            return mNumVertices;
        }

        public function set numVertices(value:int):void {
            mRawData.fixed = false;

            var i:int;
            var delta:int = value - mNumVertices;

            for (i = 0; i < delta; ++i)
                mRawData.push(0, 0, 0, 0, 0, 1, 0, 0);

            for (i = 0; i < -(delta * ELEMENTS_PER_VERTEX); ++i)
                mRawData.pop();

            mNumVertices = value;
            mRawData.fixed = true;
        }

        public function get rawData():Vector.<Number> {
            return mRawData;
        }
    }
}

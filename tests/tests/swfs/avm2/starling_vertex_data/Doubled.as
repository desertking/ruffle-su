package {
    import starling.utils.VertexData;

    public class Doubled extends VertexData {
        public function Doubled(numVertices:int) {
            super(numVertices, true);
        }

        override public function getAlpha(vertexID:int):Number {
            return super.getAlpha(vertexID) * 2;
        }
    }
}

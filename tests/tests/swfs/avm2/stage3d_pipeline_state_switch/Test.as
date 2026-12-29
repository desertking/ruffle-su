package {
    import com.adobe.utils.AGALMiniAssembler;

    import flash.display.BitmapData;
    import flash.display.MovieClip;
    import flash.display.Stage3D;
    import flash.display3D.Context3D;
    import flash.display3D.Context3DBlendFactor;
    import flash.display3D.Context3DProgramType;
    import flash.display3D.Context3DRenderMode;
    import flash.display3D.Context3DTriangleFace;
    import flash.display3D.Context3DVertexBufferFormat;
    import flash.display3D.IndexBuffer3D;
    import flash.display3D.Program3D;
    import flash.display3D.VertexBuffer3D;
    import flash.display3D.textures.Texture;
    import flash.events.Event;

    public class Test extends MovieClip {
        private var context:Context3D;

        public function Test() {
            var stage3D:Stage3D = this.stage.stage3Ds[0];
            stage3D.addEventListener(Event.CONTEXT3D_CREATE, contextCreated);
            stage3D.requestContext3D(Context3DRenderMode.AUTO, "standard");
        }

        private function solidTexture(color:uint):Texture {
            var bitmap:BitmapData = new BitmapData(4, 4, true, color);
            var texture:Texture = context.createTexture(4, 4, "bgra", false);
            texture.uploadFromBitmapData(bitmap);
            return texture;
        }

        private function program(vertex:String, fragment:String):Program3D {
            var vertexAssembly:AGALMiniAssembler = new AGALMiniAssembler(false);
            var fragmentAssembly:AGALMiniAssembler = new AGALMiniAssembler(false);
            vertexAssembly.assemble(Context3DProgramType.VERTEX, vertex, 2);
            fragmentAssembly.assemble(Context3DProgramType.FRAGMENT, fragment, 2);
            var result:Program3D = context.createProgram();
            result.upload(vertexAssembly.agalcode, fragmentAssembly.agalcode);
            return result;
        }

        private function contextCreated(event:Event):void {
            context = Stage3D(event.target).context3D;
            context.enableErrorChecking = true;
            context.configureBackBuffer(400, 300, 0, false);

            var indexes:IndexBuffer3D = context.createIndexBuffer(6);
            indexes.uploadFromVector(Vector.<uint>([0, 3, 2, 0, 1, 3]), 0, 6);
            var vertexes:VertexBuffer3D = context.createVertexBuffer(4, 5);
            vertexes.uploadFromVector(Vector.<Number>([
                -0.1, 0.1, 0, 0, 0,
                0.1, 0.1, 0, 1, 0,
                -0.1, -0.1, 0, 0, 1,
                0.1, -0.1, 0, 1, 1
            ]), 0, 4);
            context.setVertexBufferAt(0, vertexes, 0, Context3DVertexBufferFormat.FLOAT_3);
            context.setVertexBufferAt(1, vertexes, 3, Context3DVertexBufferFormat.FLOAT_2);

            var textured:Program3D = program("add op, va0, vc0\nmov v0, va1", "tex oc, v0, fs0 <2d,clamp,nearest,mipnone>");
            var tinted:Program3D = program("add op, va0, vc0\nmov v0, va1", "tex ft0, v0, fs0 <2d,clamp,nearest,mipnone>\nmul oc, ft0, fc0");
            var textures:Array = [solidTexture(0xFFFF0000), solidTexture(0xFF00FF00), solidTexture(0xFF0000FF)];

            context.clear(0.2, 0.2, 0.2, 1);
            var offset:Vector.<Number> = Vector.<Number>([0, 0, 0, 0]);
            var tint:Vector.<Number> = Vector.<Number>([1, 1, 0.5, 0.5]);
            for (var row:int = 0; row < 4; row++) {
                for (var col:int = 0; col < 6; col++) {
                    var i:int = row * 6 + col;
                    context.setProgram(i % 4 == 3 ? tinted : textured);
                    context.setTextureAt(0, textures[(i + row) % 3]);
                    if (row % 2 == 1) {
                        context.setBlendFactors(Context3DBlendFactor.SOURCE_ALPHA, Context3DBlendFactor.ONE_MINUS_SOURCE_ALPHA);
                    } else {
                        context.setBlendFactors(Context3DBlendFactor.ONE, Context3DBlendFactor.ZERO);
                    }
                    context.setCulling(row == 2 ? Context3DTriangleFace.FRONT : Context3DTriangleFace.NONE);
                    offset[0] = -0.75 + col * 0.3;
                    offset[1] = 0.6 - row * 0.4;
                    context.setProgramConstantsFromVector(Context3DProgramType.VERTEX, 0, offset);
                    context.setProgramConstantsFromVector(Context3DProgramType.FRAGMENT, 0, tint);
                    context.drawTriangles(indexes, 0, 2);
                }
            }
            context.present();
        }
    }
}

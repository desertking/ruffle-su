package {
    import flash.display.Sprite;

    public class Test extends Sprite {
        public function Test() {
            var text:String = "";
            for (var i:int = 0; i < 60; i++) {
                text += "// comment " + i + "\n  vert " + i + " ( " + (i * 0.25) + " -" + (i + 0.5) + " ) " + (i % 7) + "\t" + (i * 3) + "\r\n";
            }
            var p:Parser = new Parser(text);
            var sum:Number = 0;
            var words:int = 0;
            var tok:String;
            while (!p.eof) {
                tok = p.getNextToken();
                if (tok == "vert") {
                    p.getNextInt();
                    p.getNextToken();
                    sum += p.getNextNumber() + p.getNextNumber();
                    p.getNextToken();
                    sum += p.getNextInt() * 2 + p.getNextInt();
                    words++;
                }
            }
            trace("parsed", words, sum, p.line, p.errors);
        }
    }
}

class Parser {
    public static const COMMENT_TOKEN:String = "//";
    private var _textData:String;
    private var _parseIndex:int = 0;
    private var _reachedEOF:Boolean = false;
    private var _line:int = 0;
    private var _charLineIndex:int = 0;
    public var errors:int = 0;

    public function Parser(text:String) {
        _textData = text;
    }

    public function get eof():Boolean {
        return _reachedEOF;
    }

    public function get line():int {
        return _line;
    }

    public function getNextInt():int {
        var i:Number = parseInt(getNextToken());
        if (isNaN(i)) {
            errors++;
        }
        return i;
    }

    public function getNextNumber():Number {
        var f:Number = parseFloat(getNextToken());
        if (isNaN(f)) {
            errors++;
        }
        return f;
    }

    private function skipWhiteSpace():void {
        var ch:String;
        do {
            ch = getNextChar();
        } while (ch == "\n" || ch == " " || ch == "\r" || ch == "\t");
        putBack();
    }

    private function ignoreLine():void {
        var ch:String;
        while (!_reachedEOF && ch != "\n") {
            ch = getNextChar();
        }
    }

    public function getNextToken():String {
        var ch:String;
        var token:String = "";
        while (!_reachedEOF) {
            ch = getNextChar();
            if (ch == " " || ch == "\r" || ch == "\n" || ch == "\t") {
                if (token != COMMENT_TOKEN) {
                    skipWhiteSpace();
                }
                if (token != "") {
                    return token;
                }
            } else {
                token += ch;
            }
            if (token == COMMENT_TOKEN) {
                ignoreLine();
                token = "";
            }
        }
        return token;
    }

    private function getNextChar():String {
        var ch:String = _textData.charAt(_parseIndex++);
        if (ch == "\n") {
            ++_line;
            _charLineIndex = 0;
        } else if (ch != "\r") {
            ++_charLineIndex;
        }
        if (_parseIndex >= _textData.length) {
            _reachedEOF = true;
        }
        return ch;
    }

    private function putBack():void {
        _parseIndex--;
        _charLineIndex--;
        _reachedEOF = _parseIndex >= _textData.length;
    }
}

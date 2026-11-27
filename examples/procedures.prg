* Independently authored HeritageWare fixture.
PROCEDURE Main
LOCAL cName := "caller"

DO ShowName
ShowName()
? cName
?
RETURN

PROCEDURE ShowName
LOCAL cName := "callee"
? cName

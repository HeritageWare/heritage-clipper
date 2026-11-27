* Independently authored HeritageWare fixture.
PROCEDURE Main
LOCAL cName := "Clipper", nCount := 2

nCount := nCount * 3
IF nCount == 6
    ? "Hello, " + cName + "!"
ELSE
    ? "Unexpected result"
ENDIF
?
RETURN

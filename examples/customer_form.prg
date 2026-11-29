PROCEDURE Main
LOCAL cName := PADR("", 22), cCity := PADR("", 18), cRole := PADR("", 12)
LOCAL cScreen, cChoice, nKey

SETCOLOR("W+/B, N/W")
CLS
@ 1, 2 TO 22, 77 DOUBLE
@ 3, 8 SAY "Customer intake"
@ 4, 8 SAY "Use Tab to move between fields and Enter on the last field."
@ 6, 8 SAY PADR("Name:", 7) GET cName
@ 8, 8 SAY PADR("City:", 7) GET cCity
@ 10, 8 SAY PADR("Role:", 7) GET cRole PICTURE "!!!!!!!!!!!!"
@ 16, 20 SAY "Review the customer details."
READ
SET CURSOR OFF

cScreen := SAVESCREEN(12, 16, 19, 63)
@ 12, 16 TO 19, 63
@ 15, 20 SAY "Keep these customer details?"
@ 16, 20 SAY PADR("Y = confirm   N = discard", 38)
DO WHILE .T.
    nKey := INKEY(0)
    IF nKey < 0
        LOOP
    ENDIF
    IF nKey > 255
        LOOP
    ENDIF
    cChoice := UPPER(CHR(nKey))
    IF cChoice == "Y"
        EXIT
    ENDIF
    IF cChoice == "N"
        EXIT
    ENDIF
    IF nKey == 27
        EXIT
    ENDIF
    IF nKey == 0
        EXIT
    ENDIF
ENDDO
RESTSCREEN(12, 16, 19, 63, cScreen)

IF cChoice == "Y"
    @ 18, 8 SAY "Confirmed: " + ALLTRIM(cName) + " / " + ALLTRIM(cCity) + " / " + ALLTRIM(cRole)
ELSE
    @ 18, 8 SAY "Customer details discarded."
ENDIF
@ 20, 8 SAY "Press any key to exit."
INKEY(0)
RETURN

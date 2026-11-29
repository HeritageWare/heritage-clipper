PROCEDURE Main
LOCAL oBrowse, aActions, nAction, cName

USE customers.dbf ALIAS Customers NEW
INDEX ON UPPER(NAME) TO customers.ntx

SET CURSOR OFF
CLS
@ 1, 2 SAY "Customers"
@ 2, 2 SAY "Use the arrow keys to choose an action. Enter selects, Esc exits."

oBrowse := TBrowseDB(4, 2, 13, 47)
oBrowse:addColumn(TBColumnNew("Name", {|| CUSTOMERS->NAME}))
oBrowse:addColumn(TBColumnNew("City", {|| CUSTOMERS->CITY}))
aActions := {"Edit name", "Next customer", "Previous customer", "First customer", "Last customer", "Exit"}

DO WHILE .T.
    oBrowse:forceStable()
    nAction := ACHOICE(4, 52, 8, 76, aActions)
    IF nAction == 0
        EXIT
    ENDIF
    IF nAction == 6
        EXIT
    ENDIF
    IF nAction == 1
        cName := CUSTOMERS->NAME
        SET CURSOR ON
        @ 16, 2 SAY "Name:" GET cName
        READ
        SET CURSOR OFF
        IF cName == NAME
            @ 18, 2 SAY PADR("Name unchanged.", 46)
        ELSE
            REPLACE NAME WITH cName
            @ 18, 2 SAY PADR("Saved: " + ALLTRIM(NAME), 46)
            oBrowse:refreshAll()
        ENDIF
    ENDIF
    IF nAction == 2
        oBrowse:down()
    ENDIF
    IF nAction == 3
        oBrowse:up()
    ENDIF
    IF nAction == 4
        oBrowse:goTop()
    ENDIF
    IF nAction == 5
        oBrowse:goBottom()
    ENDIF
ENDDO

USE
@ 21, 2 SAY "Customers closed."
RETURN

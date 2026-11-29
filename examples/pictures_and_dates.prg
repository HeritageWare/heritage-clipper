#command SHOW <value> AT <row> => @ <row>, 4 SAY <value>

PROCEDURE Main
LOCAL cPhone := "4155550100", cCode := "old7", nAmount := 12.50
LOCAL dDue := STOD("20280229")

SET DATE BRITISH
SET CENTURY ON
CLS

@ 2, 4 SAY "Phone: " GET cPhone PICTURE "@R (999) 999-9999"
@ 4, 4 SAY "Code:  " GET cCode PICTURE "@!K ANXX"
@ 6, 4 SAY "Amount:" GET nAmount PICTURE "@EZ 999,999.99"
@ 8, 4 SAY "Due:   " GET dDue
READ

SHOW "Stored phone: " + cPhone AT 11
SHOW "Stored code:  " + ALLTRIM(cCode) AT 12
SHOW "Amount:       " + ALLTRIM(TRANSFORM(nAmount, "@E 999,999.99")) AT 13
SHOW "Day after due date: " + DTOC(dDue + 1) AT 14
SHOW "Press any key to exit." AT 16
INKEY(0)

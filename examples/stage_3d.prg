PROCEDURE Main
LOCAL cOriginal := "Customer notes", cMemo, cCustomer

USE lookup ALIAS lookup NEW
INDEX ON CITY TO lookup_by_city
USE customers ALIAS customers NEW
INDEX ON NAME TO by_name
INDEX ON CITY TO by_city
SET INDEX TO by_name, by_city
SET ORDER TO 2
SET RELATION TO CITY INTO lookup
GO TOP

@ 1, 2 SAY "Customers by city"
DBEDIT(3, 2, 10, 45, {"CITY", "NAME"})
cCustomer := ALLTRIM(lookup->NAME)
@ 12, 2 SAY "Related customer: " + cCustomer
@ 14, 2 SAY "Edit the note. Ctrl+W saves, and Esc cancels."
cMemo := MEMOEDIT(cOriginal, 15, 2, 19, 45)
ALTD()
@ 21, 2 SAY "Note: " + cMemo
RETURN

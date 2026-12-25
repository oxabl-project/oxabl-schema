/* Synthetic rows for the opt-in test of the Data and Health screens. */
DEFINE VARIABLE cNames  AS CHARACTER NO-UNDO
    INITIAL "Zoë Müller,José Peña,Åsa Öberg,Łukasz Żak,Chloé Dubois,Søren Ærø,Ming Li 李明,Ana Silva,Bob Stone,Eve Park".
DEFINE VARIABLE cCities AS CHARACTER NO-UNDO
    INITIAL "Zürich,Kraków,São Paulo,Reykjavík,Montréal,Oslo,Lyon,Århus".
DEFINE VARIABLE cWords  AS CHARACTER NO-UNDO
    INITIAL "prefers email,red paint on the door,late payer,calls on Mondays,wants a catalogue,".
DEFINE VARIABLE cStates AS CHARACTER NO-UNDO INITIAL "open,shipped,paid,cancelled".
DEFINE VARIABLE cKinds  AS CHARACTER NO-UNDO INITIAL "login,view,buy".
DEFINE VARIABLE i AS INTEGER NO-UNDO.
DEFINE VARIABLE j AS INTEGER NO-UNDO.

DO i = 1 TO 3000 TRANSACTION:
    CREATE Customer.
    ASSIGN Customer.CustNum = i
           Customer.Name = ENTRY((i MODULO 10) + 1, cNames) + " " + STRING(i)
           Customer.City = ENTRY((i MODULO 8) + 1, cCities)
           Customer.Balance = ((i * 37) MODULO 10000) / 100 - 20
           Customer.Since = (IF i MODULO 97 = 0 THEN ? ELSE DATE(1, 1, 2015) + (i * 3) MODULO 3600)
           Customer.Active = i MODULO 5 <> 0
           Customer.Notes = ENTRY((i MODULO 6) + 1, cWords)
           Customer.Phone[1] = "+41 44 " + STRING(100000 + i)
           Customer.Phone[2] = (IF i MODULO 3 = 0 THEN ? ELSE "+41 79 " + STRING(200000 + i)).
    IF i MODULO 101 = 0 THEN Customer.Notes = ?.
    IF i MODULO 50 = 0 THEN
        Customer.Notes = "A long note: " + FILL("the customer asked for a new quote and a visit next spring, ", 6) + "end".
END.
DO j = 0 TO 4:
    DO i = j * 1000 + 1 TO j * 1000 + 1000 TRANSACTION:
        CREATE Order.
        ASSIGN Order.OrderNum = i
               Order.CustNum = ((i * 7) MODULO 3000) + 1
               Order.OrderDate = DATE(1, 1, 2020) + (i MODULO 1500)
               Order.Total = ((i * 131) MODULO 500000) / 100
               Order.OrderStatus = ENTRY((i MODULO 4) + 1, cStates).
    END.
END.
DO j = 0 TO 149:
    DO i = j * 1000 + 1 TO j * 1000 + 1000 TRANSACTION:
        CREATE Event.
        ASSIGN Event.Id = i
               Event.Kind = ENTRY((i MODULO 3) + 1, cKinds)
               Event.Happened = DATE(1, 1, 2023) + (i MODULO 700)
               Event.Note = (IF i MODULO 40000 = 7 THEN "a rare event" ELSE "event " + STRING(i)).
    END.
END.
QUIT.

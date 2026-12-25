/* Work for the charts: reads every customer, changes a few, adds events. */
DEFINE VARIABLE iUntil AS INT64   NO-UNDO.
DEFINE VARIABLE iNext  AS INTEGER NO-UNDO INITIAL 200000.
DEFINE VARIABLE i      AS INTEGER NO-UNDO.

iUntil = ETIME + 120000.
DO WHILE ETIME < iUntil:
    FOR EACH Customer NO-LOCK WHERE Customer.CustNum >= 2:
        i = i + 1.
    END.
    DO TRANSACTION:
        FOR EACH Order EXCLUSIVE-LOCK WHERE Order.OrderNum <= 50:
            Order.Total = Order.Total + 1.
        END.
        DO i = 1 TO 20:
            iNext = iNext + 1.
            CREATE Event.
            ASSIGN Event.Id = iNext Event.Kind = "load" Event.Happened = TODAY.
        END.
    END.
    PAUSE 1 NO-MESSAGE.
END.
QUIT.

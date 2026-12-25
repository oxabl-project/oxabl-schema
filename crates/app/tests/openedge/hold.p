/* Holds a lock that another session waits for. */
DO TRANSACTION:
    FIND Customer WHERE Customer.CustNum = 1 EXCLUSIVE-LOCK.
    PAUSE 120 NO-MESSAGE.
END.
QUIT.

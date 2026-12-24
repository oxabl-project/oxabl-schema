PROCEDURE putFact:
    DEFINE INPUT PARAMETER pcKey   AS CHARACTER NO-UNDO.
    DEFINE INPUT PARAMETER pcValue AS CHARACTER NO-UNDO.

    RUN sendLine("FACT" + gcTab + pcKey + gcTab + toValue(pcValue)).
END PROCEDURE.

FUNCTION numberText RETURNS CHARACTER (INPUT piValue AS INT64):
    IF piValue = ? THEN RETURN ?.
    RETURN STRING(piValue).
END FUNCTION.

FUNCTION startParam RETURNS INT64 (INPUT pcName AS CHARACTER):
    DEFINE VARIABLE hBuf   AS HANDLE NO-UNDO.
    DEFINE VARIABLE hQuery AS HANDLE NO-UNDO.
    DEFINE VARIABLE iValue AS INT64  NO-UNDO INITIAL ?.
    DEFINE VARIABLE n      AS INTEGER NO-UNDO.

    hBuf = dbBuffer("_DbParams").
    IF hBuf = ? OR vstField(hBuf, "_DbParams-Name") = ? THEN RETURN ?.
    hQuery = openQuery(hBuf, "").
    IF hQuery = ? THEN RETURN ?.
    DO WHILE nextRecord(hQuery) AND n < 1000:
        n = n + 1.
        IF vstText(hBuf, "_DbParams-Name") = pcName THEN DO:
            iValue = INT64(vstText(hBuf, "_DbParams-Value")) NO-ERROR.
            LEAVE.
        END.
    END.
    DELETE OBJECT hQuery.
    DELETE OBJECT hBuf.
    RETURN iValue.
END FUNCTION.

PROCEDURE doFacts:
    DEFINE VARIABLE hBuf     AS HANDLE    NO-UNDO.
    DEFINE VARIABLE cVersion AS CHARACTER NO-UNDO.

    IF NUM-DBS < 1 THEN DO:
        RUN refuseWith("No database is connected.").
        RETURN.
    END.
    hBuf = dbBuffer("_DbStatus").
    IF hBuf <> ? THEN hBuf:FIND-FIRST("", NO-LOCK) NO-ERROR.
    cVersion = vstText(hBuf, "_DbStatus-OEVersion").
    IF cVersion = ? OR cVersion = "" THEN cVersion = PROVERSION(1).
    RUN putFact("logical_name", LDBNAME(1)).
    RUN putFact("openedge_version", cVersion).
    RUN putFact("block_bytes", numberText(vstInt(hBuf, "_DbStatus-DbBlkSize"))).
    RUN putFact("codepage", DBCODEPAGE(1)).
    RUN putFact("collation", DBCOLLATION(1)).
    RUN putFact("table_range", numberText(startParam("-tablerangesize"))).
    RUN putFact("index_range", numberText(startParam("-indexrangesize"))).
    IF hBuf <> ? THEN DELETE OBJECT hBuf.
    RUN sendLine("OK").
END PROCEDURE.

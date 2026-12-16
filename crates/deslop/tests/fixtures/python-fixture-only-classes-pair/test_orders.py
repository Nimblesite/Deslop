import pytest


class TestOrders:
    @pytest.fixture
    def session(self):
        engine = create_engine(DATABASE_URL)
        connection = engine.connect()
        transaction = connection.begin()
        maker = sessionmaker(bind=connection)
        yield maker()
        transaction.rollback()
        connection.close()

    @pytest.fixture
    def replica(self):
        engine = create_engine(REPLICA_URL)
        connection = engine.connect()
        transaction = connection.begin()
        maker = sessionmaker(bind=connection)
        yield maker()
        transaction.rollback()
        connection.close()


CURRENCIES = {"AUD": 2, "JPY": 0}

class Ledger:
    def close(self):
        for row in self.rows:
            row.lock()
